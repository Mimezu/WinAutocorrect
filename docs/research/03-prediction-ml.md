# 03 — Prediction ("ghost text") and whether to build a personal neural network

Research note, 2026-12-03. Part of the WinAutocorrect tech research. Companion to the note on the deterministic correction engine (SymSpell / n-gram / noisy channel).

Every number below says where it comes from. "Estimate" means I derived it; "untested" means nobody has measured it on this machine yet. Nothing here was run on the 9800X3D. The first thing v2 should do is measure.

---

## 0. The short answer

**Should the app build and maintain a neural network based on the user? No, not as the thing that learns.** A network trained from the user's own text alone cannot learn a language: a heavy typist produces about 1–2 million words a year (estimate: 40 wpm × 1.5 h/day × 365 ≈ 1.3M words), and the smallest keyboard LMs that work were trained on hundreds of millions of sentences (Gboard's 1.4M-parameter model: 600M sentences, 1.5M phones, 4–5 days; [arXiv 1811.03604](https://ar5iv.labs.arxiv.org/html/1811.03604)). Training per keystroke is also the slowest way to learn anything: a count-based model learns a new name the instant it is typed; a network needs an optimizer pass.

**Is a neural network the fastest way to good predictions? No. The fastest way is statistical.** A personal n-gram / prefix trie with a recency cache answers in microseconds, learns instantly, never invents names, and is what every shipped keyboard still uses *underneath* the neural part (Gboard's n-gram FST with "personalized user history, contact, and email models"; Gmail Smart Compose's per-user Katz n-gram mixed with the global model at α = 0.4; [Smart Compose paper](https://ar5iv.arxiv.org/html/1906.00080)).

**Can a neural model work here? Yes, as the fluency layer, not the memory layer.** A pretrained, frozen, small general model (recommended: Qwen3-0.6B, Apache-2.0, 119 languages, pure transformer) run through llama.cpp on the CPU, with its token distribution *mixed* with the user's personal n-gram and *biased* toward the user's vocabulary, gives sentence-level predictions in English and French. The user's data goes into the n-gram (instant), into the logit bias (instant), and optionally into a LoRA adapter retrained at night (minutes on the GPU, hours on a CPU). That is the hybrid every big vendor converged on, and it is the recommendation in §6.

**Stage it**: v1 ships ghost text from the statistical layer alone (sub-millisecond, tiny, safe). v2 adds the neural layer behind the same interface. v3 (optional) trains our own 30–50M EN+FR transformer by hand, WowHelper-style, only if v2 proves too heavy for laptops.

---

## 1. Options for the predictor

Latency figures are for one prediction after one keystroke, on the 9800X3D (8 Zen 5 cores, AVX-512, 96 MB L3). "Context" is the text before the caret the model sees.

### How I estimated CPU speeds

I found no published llama.cpp numbers for a 0.5–1B model on a Zen 5 desktop. Two anchors exist:

- LFM2.5-350M, llama.cpp Q4, CPU of a Ryzen AI Max 395+ (16 Zen 5 cores): **2 900 tok/s prefill, 313 tok/s decode**, 434 MB peak ([Liquid AI, March 2026](https://www.liquid.ai/blog/lfm2-5-350m-no-size-left-behind)). Vendor-reported.
- Mistral-7B Q8_0, pp2048, 16-core Zen 5, llama.cpp CPU BLAS: **90 tok/s** ([OpenBenchmarking](https://openbenchmarking.org/result/2501266-NE-RYZEN595072&export=html)).

Both give roughly 0.6–1.0 × 10¹² parameter·tokens/s for prefill on 16 Zen 5 cores. Halving for 8 cores: **~0.3–0.5 × 10¹² param·tok/s**. Decode is memory-bound: dual-channel DDR5 at ~60–80 GB/s divided by the weight size in bytes. The 96 MB L3 does not hold a 0.6B model, so no L3 bonus. AVX-512 matters: llamafile reported ~10× faster prompt evaluation on Zen 4 after adding AVX-512 kernels ([Phoronix](https://www.phoronix.com/news/Llamafile-0.7)). **Treat every number below as ±2× until `llama-bench -ngl 0` is run on this machine.**

### (a) Personal n-gram / PPM / prefix trie with recency cache

- **What**: word 3–5-gram with Katz or Kneser-Ney backoff (what Gboard's decoder uses: Katz-smoothed Bayesian-interpolated 5-gram, 1.25M n-grams, 164k unigrams; [1811.03604](https://ar5iv.labs.arxiv.org/html/1811.03604)), a character trie for completing the current word, and a cache that boosts words used in the last few hundred words of this window (the classic cache LM; neural version in [Grave et al. 2016](https://arxiv.org/abs/1612.04426)). PPM (prediction by partial matching, Dasher's model) is the character-level cousin: order-5 contexts, blends orders, ~2 bits/char on English, adapts as you type ([Ward & MacKay](https://arxiv.org/pdf/cs/0204030)).
- **Latency**: a hash lookup per order. **< 50 µs** (estimate; it is a handful of hash probes).
- **Memory**: a personal 5-gram over 2M tokens is a few million entries. **10–60 MB** in a compact trie; a general EN+FR background 3-gram pruned to ~10M entries, **~100–200 MB** on disk, or skip it and let the neural model be the background.
- **Quality**: Gboard measured its n-gram at top-1 recall 13.0 % vs 16.5 % for the neural CIFG on the same logs; live click-through 2.13 % vs 2.36 % ([1811.03604](https://ar5iv.labs.arxiv.org/html/1811.03604)). So the neural model is about 25 % relatively better at next-word, not 2×. An n-gram cannot finish a sentence it has never seen, and it cannot use the thread's topic beyond the cache. It *can* finish the current word, finish the user's own set phrases ("à plus tard", "see you in Orgrimmar"), and learn a new name after one sighting.
- **Verdict**: mandatory. It is the memory of the system and the safety net.

### (b) Small word/subword LSTM or GRU (the classic SwiftKey / Gboard models)

- **What Gboard shipped (2018)**: a CIFG LSTM, 96-dim embeddings, one layer of 670 units, 10k-word vocabulary, 1.4M parameters, **1.4 MB** quantized; design target "keyboard response within 20 ms" ([1811.03604](https://ar5iv.labs.arxiv.org/html/1811.03604)). An academic on-device LSTM from 2018: 7.40 MB, 6.47 ms per prediction on a phone ([Yu et al., COLING 2018](https://aclanthology.org/C18-2028/)). SwiftKey's 2015–2016 neural engine was the first on-phone neural keyboard, replacing an n-gram that "can only accurately predict words that have been seen before in the same word sequence" ([VentureBeat](https://venturebeat.com/mobile/swiftkey-mobile-keyboard-neural-networks)).
- **Latency on this CPU**: a 1–10M-parameter recurrent step is a few hundred thousand to a few million multiply-adds: **< 1 ms**, single thread (estimate; WowHelper's hand-written 72k-weight CNN does 9.4M multiply-adds in 0.9–1.0 ms in plain loops, `docs/NN-LAB.md`).
- **Memory**: 2–40 MB.
- **Quality**: next word, mostly one word at a time; weak at multi-word, weak on rare words because the vocabulary is closed (10k words covers neither French accents nor game lore). Needs 100M+ sentences of training text that we would have to collect and train on ourselves.
- **Verdict**: skip. Everything it does, (c) does better at the same cost, and (d) does better still with no training.

### (c) Tiny transformer LM, 5–50M parameters, trained or distilled for EN+FR

- **What Apple shipped (iOS 17 / macOS Sonoma, 2023)**: Apple said autocorrect got "a transformer language model… state-of-the-art on-device model for word prediction" that runs "every time you press a key" ([Apple newsroom](https://www.apple.com/ca/newsroom/2023/06/ios-17-makes-iphone-more-personal-and-intuitive/)). Jack Cook's analysis of the Sonoma bundle: GPT-2-style decoder, **6 blocks, hidden 512, ~34M parameters, 15 000-token SentencePiece vocabulary** with 100 emojis and 79 contractions, found in `RequiredAssets_en.bundle/…/unilm.bundle`, run by the `AppleSpell` process; it suggests "usually the current word, occasionally one or two words when very obvious" ([jackcook.com](https://jackcook.com/2023/09/08/predictive-text.html)). That is the proof that 34M is enough for word-level ghost text in one language.
- **Latency on this CPU**: ~2 × 34M = 68 MFLOP per token. One core with AVX-512 f32 doing 30–60 GFLOPS realistic: **~1–2 ms per token**. Prefill of 300 tokens of fresh context: ~20 GFLOP, **~50–100 ms on 8 threads** the first time, then **~2 ms per keystroke** with a KV cache (estimates). A 4-word (≈6-token) completion: **~10 ms**.
- **Memory**: 34M × 4 bytes = **136 MB f32**, 68 MB f16, ~40 MB int8. KV cache for 512 tokens: 6 layers × 2 × 512 × 512 × 2 bytes ≈ 6 MB per window.
- **How to build**: exactly the WowHelper pattern (`src/node_net.rs`, `tools/nn-lab/train.py`, `docs/NN-LAB.md`): PyTorch defines and trains, writes a flat little-endian weight file, Rust re-implements the five layer types by hand (embedding, RMSNorm/LayerNorm, attention, MLP, output) and a parity test checks logits to 1e-3. A decoder block is ~200 lines of Rust. Tokenizer: train a 16–24k SentencePiece/BPE on the EN+FR corpus (Apple used 15k; keep accents as single tokens and include the user's casing marks like Apple's `_U_CAP_`).
- **Data**: 20 tokens/parameter is the Chinchilla rule of thumb; small models keep improving well past it. Budget **1–3B tokens**, half French, half English, weighted toward chat/email register (FineWeb-2 FR, FineWeb-Edu EN, OpenSubtitles EN/FR, Wikipedia FR/EN; all redistributable). Training cost: 6 × 34M × 2B ≈ 4 × 10¹⁷ FLOP. On the 7900 XT at a realistic 15–25 TFLOPS fp16/bf16: **~5–8 hours**. On the 8-core CPU at ~0.5 TFLOPS: **~10 days**. GPU is required for this option; see §2 for the AMD-on-Windows situation.
- **Quality**: word completion and 1–2 word prediction at Apple's level, in two languages if trained on both. It will not write a sentence, and it knows nothing of "Orgrimmar" unless the n-gram or logit bias tells it.
- **Verdict**: the right v3 if v2's 0.6B model proves too heavy for the laptop target. Not v2, because the training pipeline is a project of its own and a pretrained model gives more for zero training.

### (d) Small open LLM (0.3–2B), quantized, via llama.cpp

What exists today, with license and French standing:

| Model | Params | License | Languages / French | Architecture | Notes |
|---|---|---|---|---|---|
| **Qwen3-0.6B** (Apr 2025) | 0.6B (0.44B non-embedding), 28 layers, 32k ctx | Apache-2.0 | "100+ languages" (119 listed by Qwen); French solid for its size | Pure transformer (GQA, 8 KV heads) | Base and post-trained variants. **Recommended.** [HF card](https://huggingface.co/Qwen/Qwen3-0.6B) |
| Qwen3.5-0.8B / 2B (Feb 2026) | 0.8B, 24 layers, 262k ctx; 2B | Apache-2.0 | 201 languages; MMMLU 44.3 (0.8B), 63.1 (2B) | **Hybrid**: 3 Gated DeltaNet blocks per 1 attention block | Better quality, but recurrent state breaks cheap KV rollback (see below). Base variant exists. [HF card](https://huggingface.co/Qwen/Qwen3.5-0.8B) |
| Gemma 3 270M / 1B (Aug 2025 / Mar 2025) | 270M; 1B, 32k ctx | **Gemma Terms of Use** (custom, use restrictions) | "140+ languages"; 1B scores Global-MMLU-Lite 24.9 (≈ chance), WMT24++ ChrF 36.7 | Pure transformer | 270M is built "for fine-tuning on specific tasks" ([Google blog](https://developers.googleblog.com/en/introducing-gemma-3-270m/)). Weak French at this size. [1B card](https://huggingface.co/google/gemma-3-1b-it) |
| LFM2 350M / 700M / 1.2B; LFM2.5-350M (2025–26) | 350M–1.2B | LFM Open License v1.0 (custom; check commercial terms) | French listed among 8 languages | Hybrid conv + attention | Fastest CPU numbers published (350M: 2.9k prefill / 313 decode on 16 Zen 5 cores). Recurrent-ish state. [HF](https://huggingface.co/LiquidAI/LFM2-700M), [tech report](https://arxiv.org/abs/2511.23404) |
| SmolLM2 135M / 360M / 1.7B; SmolLM3-3B | | Apache-2.0 | SmolLM2 is English-centric; SmolLM3 adds French | Pure transformer | SmolLM3-3B too big for per-keystroke. [HF](https://huggingface.co/HuggingFaceTB/SmolLM3-3B) |
| Ministral 3 3B (Dec 2025) | 3.4B + 0.4B vision | Apache-2.0 | French native (Mistral) | Pure transformer | Too big for ghost text on a laptop; **good offline fallback for the FR→EN translation hotkey**. [Mistral docs](https://docs.mistral.ai/models/ministral-3-3b) |
| Phi-4-mini (Feb 2025) | 3.8B, 200k vocab | MIT | 23 languages incl. French | Pure transformer | Too big for per-keystroke. [HF](https://huggingface.co/microsoft/Phi-4-mini-instruct) |
| Gemma 4 E2B / E4B (2026) | 2.3B effective (5.1B with embeddings) | Apache-2.0 | multilingual | | Too big for per-keystroke; no 270M-class Gemma 4 found. [HF](https://huggingface.co/google/gemma-4-E4B-it) |

I did not find Qwen3.6 or Qwen3.8 models below 27B as of today ([Qwen3.6 collection](https://huggingface.co/collections/Qwen/qwen36)).

**Why a pure transformer and not the newer hybrids.** Ghost text re-runs the model on every keystroke, including backspaces and caret jumps. With an attention-only model the KV cache is exact at every position: `llama_memory_seq_rm(mem, seq, pos, -1)` drops everything after position `pos` and the model continues from there (this is what llama.cpp's own lookup example does; [examples/lookup/lookup.cpp](https://sources.debian.org/src/llama.cpp/8064%2Bdfsg-1/examples/lookup/lookup.cpp)). Recurrent / Gated-DeltaNet / conv-state models carry state that cannot be truncated; llama.cpp needs checkpoints at valid positions and otherwise re-processes the whole prompt ([issue #24055 and PR #25592 via this write-up](https://www.vincentschmalbach.com/why-llamacpp-reprocesses-the-whole-prompt-after-every-tool-call-and-how-to-keep-the-kv-cache-warm/)). Qwen3-0.6B's quality is enough for ghost text; Qwen3.5-0.8B's extra quality is not worth losing cheap rollback. Revisit when llama.cpp's checkpointing for hybrids is solid.

**Latency, Qwen3-0.6B, CPU, 8 threads (estimates; untested):**

| Step | Cost | Estimate |
|---|---|---|
| Cold prefill, 300 tokens (new window, no cache) | 0.6B × 300 = 1.8 × 10¹¹ param·tok | **0.4–0.7 s** (Q8), hidden by debounce; only on window switch |
| Warm prefill after one keystroke (1–2 new tokens, KV cache reused) | 1–2 forward passes | **5–15 ms** |
| Decode one token | memory-bound: 0.64 GB (Q8) / ~70 GB/s | **~9 ms** (Q8), **~6 ms** (Q4_K_M) |
| 4-word ghost text (~6 tokens, greedy) | 6 decodes | **40–60 ms** |
| Rescoring 4 correction candidates at a word boundary (§5) | 4 × 2–3 tokens, batched | **20–40 ms** |

On a 4-core laptop without AVX-512, multiply by 3–5: a 4-word suggestion lands in **150–300 ms**. That is acceptable for ghost text (it is not on the typing path) but it is the reason v3 exists.

**GPU (Vulkan, 7900 XT)**: prefill of 300 tokens for a 0.6B model is a few milliseconds of compute; the floor is dispatch overhead, so TTFT ≈ **10–30 ms** and decode ≈ 2–4 ms/token (estimate). The costs: ~1 GB of VRAM taken while the user plays a game on the same GPU, Vulkan driver spin-up, and the Vulkan SDK at build time (`llama-cpp-2` feature `vulkan` sets `GGML_VULKAN` and on Windows wants `VULKAN_SDK`; [docs.rs](https://docs.rs/crate/llama-cpp-2/latest/features), [build.rs](https://docs.rs/crate/llama-cpp-sys-2/0.1.83/source/build.rs)). Default to CPU; offer GPU as a setting.

**Speculative tricks that apply**: ghost text generates 2–8 tokens, so decode is small and prefill dominates; prefix caching is the trick that matters. llama.cpp's n-gram self-speculation (`--spec-type ngram-simple|ngram-cache|ngram-map-k`, [docs/speculative.md](https://raw.githubusercontent.com/ggml-org/llama.cpp/master/docs/speculative.md)) is useful in one place: draft from *our personal n-gram*, verify with the LLM in one batched pass. That turns a 6-token completion into one or two forward passes when the user is typing something they have typed before.

**Runtimes, Rust side:**

- **llama.cpp via `llama-cpp-2`** (bindings, actively released; Vulkan feature). Pros: every quant format, AVX-512 kernels, GGUF for all the models above, exact KV manipulation API, logit bias and grammar samplers built in. Cons: a C++ dependency compiled at build time; a 5–10 MB DLL. **Recommended.**
- **candle** (pure Rust, Hugging Face): has `quantized_qwen3` GGUF loading on CPU. Third-party reports show its CPU quantized path dequantizes to f32 then runs f32 GEMV, which one project measured as 3× slower than hand-written AVX2 int8 kernels on Qwen3-0.6B-Q8 on a 9900X ([rage-quant write-up](https://dev.to/onceupontry/rage-quant-3x-faster-llm-inference-on-cpu-with-pure-rust-quantized-gemv-1hdn)); another found candle 7–20× slower than ONNX Runtime on a small encoder ([Manticore](https://dev.to/sanikolaev/14-faster-embeddings-how-we-rebuilt-the-onnx-path-in-manticore-4eom)). Fine for a 34M model, too slow for 0.6B per keystroke. Not verified by me.
- **ort (ONNX Runtime)**: 2.0 still at rc.13 (wraps ORT 1.28; [docs.rs](https://docs.rs/crate/ort/latest)). DirectML is "legacy" at Microsoft: still supported, new work moved to Windows ML, whose hardware providers need **Windows 11 24H2** ([Microsoft](https://learn.microsoft.com/en-in/windows/ai/new-windows-ml/supported-execution-providers), [WindowsML README](https://github.com/microsoft/WindowsML)). On Windows 10 22H2 that leaves CPU ORT or legacy DirectML. Exporting a decoder with KV cache to ONNX is fiddly. Skip for the LM; reconsider for a classifier.
- **rten / tract** (pure Rust ONNX): rten has AVX-512 and int8 paths ([docs.rs](https://docs.rs/crate/rten)); good for a 30–50M model if we prefer ONNX over a hand-written forward. No benchmark data found for LM decoding.
- **By hand**: right for option (c) only, like WowHelper. Not for 0.6B: the quantized matmul kernels are the whole game and llama.cpp has spent years on them.

---

## 2. Personalisation that works in practice

### 2.1 What the big three actually do

- **Gboard**: a neural next-word model (CIFG LSTM, 1.4 MB) trained by federated learning across phones, plus the n-gram decoder with per-user history/contacts/email models. All Gboard LMs trained on user data now carry differential-privacy guarantees; 30+ on-device LMs in 7+ languages ([Google Research blog, Feb 2024](https://research.google/blog/advances-in-private-training-for-production-on-device-language-models/); [2305.18465](https://arxiv.org/abs/2305.18465)). The federation is a *population* learner; the per-user part is still n-gram and history.
- **Gmail Smart Compose**: a global neural LM (chosen over Transformer/seq2seq for latency, p90 target < 60 ms, inference on almost every keystroke) **mixed with a per-user Katz n-gram built from the user's Sent mail**, `P = 0.4·P_personal + 0.6·P_global`, re-trained periodically; shows only the top beam, only when the length-normalised log-probability clears a threshold tuned to a target trigger rate; personalisation gave +6 % CTR and +10 % ExactMatch ([1906.00080](https://ar5iv.arxiv.org/html/1906.00080)).
- **Apple (iOS 17+)**: one ~34M transformer per language on-device, "personalized to each user" with predictions improving "based on the phrases and words a user uses" ([Apple](https://www.apple.com/ca/newsroom/2023/06/ios-17-makes-iphone-more-personal-and-intuitive/)); Apple does not say how. The vocabulary has user-facing control tokens; the learned-words list and contacts feed the lexicon. Shows a suggestion rarely, when very sure ([jackcook.com](https://jackcook.com/2023/09/08/predictive-text.html)).

Pattern: **frozen (or population-trained) neural model for fluency, per-user counts for memory, interpolation at the probability level, confidence gate on display.**

### 2.2 Techniques, ranked by what they buy us

1. **Interpolate the personal n-gram with the LM** (Smart Compose's α). Per candidate word: `p = α·p_ngram(word | last 2–4 words) + (1−α)·p_LM(word)`. Start α = 0.3, learn it per app from accept/reject logs. Cost: nothing. Effect: the user's phrases, names and bilingual habits dominate when they exist; the LM fills the rest. This is also where a word that has *never* been typed gets α·0 and must earn its place from the LM alone (§4).
2. **Logit bias toward the user's vocabulary.** llama.cpp exposes per-token logit bias in the sampler. Add +1 to +3 to the first token of every word in the personal lexicon (and of every word visible in the window, §3). Cost: nothing. Effect: a 0.6B model that never saw "Mimezu" will happily complete it once biased, because the rest of the word is copy-through.
3. **Neural cache / kNN over the window** ([Grave 2016](https://arxiv.org/abs/1612.04426); [kNN-LM, Khandelwal 2020](https://arxiv.org/abs/1911.00172)). kNN-LM's weakness is the datastore size (1024-dim vectors per token); for one user and one window it is a few thousand vectors and costs microseconds. The cheap form is a count cache over the last ~500 words on screen, which (1) already is. Keep the vector form for v3 if measurements show topic drift the counts cannot catch.
4. **LoRA fine-tuning at night on the user's own text.** Feasible and useful, but third in line.
   - **Data**: the user's accepted text (the keystroke log after corrections), a few MB a year. Train on everything from the last 6–12 months, weight recent weeks higher.
   - **Cost**: Qwen3-0.6B LoRA over 2M tokens ≈ 4–7 × 10¹⁵ FLOP. **7900 XT: ~5–10 min. CPU (8 cores): ~1.5–3 h** (estimates from FLOP counts at 15–20 TFLOPS GPU / ~0.7 TFLOPS CPU effective). A 34M model fine-tunes fully on CPU in **~10–20 min**.
   - **Windows + AMD reality**: PyTorch on ROCm runs natively on Windows since Sept 2025 (ROCm 6.4.4, now 7.2.1), but the matrix lists **Windows 11 only**, PyTorch 2.9, and the RX 7900 XTX / RX 7700, not the 7900 XT ([AMD matrix](https://rocm.docs.amd.com/projects/radeon-ryzen/en/latest/docs/compatibility/compatibilityrad/windows/windows_compatibility.html)); AMD's playbook says LoRA works there, QLoRA (bitsandbytes) does not ([AMD](https://developer.amd.com/playbooks/pytorch-finetuning)). The 7900 XT is gfx1100 like the XTX so it very likely works, but it is unsupported and the OS is wrong. **WSL2** is the supported route on this PC: the RX 7900 XT is listed in the WSL matrix with PyTorch 2.6 on ROCm 6.4.2 ([AMD WSL matrix](https://rocm.docs.amd.com/projects/radeon-ryzen/en/latest/docs/compatibility/compatibilityrad/wsl/wsl_compatibility.html)); whether that works on Windows 10 22H2 is **untested**. Alternatives: llama.cpp has a CPU LoRA trainer (`examples/training/finetune.cpp`, `llama_opt_*`; [source](https://huggingface.co/datasets/echodict/llama.cpp/raw/main/examples/training/finetune.cpp)) which would keep the whole loop in one binary, no Python, at the ~2 h CPU cost. Only an overnight job either way.
   - **Drift**: LoRA on 2M tokens of one person's chat *will* drift a 0.6B model (more typos, less French grammar, over-confident on the user's phrases). Mitigations: low rank (8), few epochs (1), mix 30 % of a general EN+FR replay set into every nightly run, keep the base weights frozen, and **evaluate before swapping**: perplexity on a held-out week of the user's text must improve and perplexity on a fixed general FR+EN set must not worsen by more than 2 %; otherwise keep the previous adapter. The adapter is a file; roll back is deleting it.
5. **Continual learning of the network itself (online SGD per keystroke)**: no. It is slow, drifts, and buys nothing over 1–3, which already learn instantly.

---

## 3. Using the window's context

### What to feed

Order of value for the money:

1. **The last ~200–400 tokens before the caret** in the focused control. Two sources: (i) our own keystroke buffer (we see every key, so we always have what the user typed in this field as long as the caret was not moved by mouse); (ii) **UI Automation**: `IUIAutomationTextPattern2::GetCaretRange` gives a zero-length range at the caret (Windows 8+; `isActive` tells whether the control has focus) ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/api/uiautomationclient/nf-uiautomationclient-iuiautomationtextpattern2-getcaretrange)); fall back to `GetSelection`, which returns a degenerate range at the insertion point when nothing is selected ([Microsoft](https://learn.microsoft.com/en-us/windows/win32/WinAuto/uiauto-implementingtextandtextrange)). Then `MoveEndpointByUnit(Start, Character, -N)` and `GetText(N)`. Chromium-based browsers (Chrome, Edge, Electron apps like Discord, Slack, VS Code) expose UIA natively by default since Chrome 138 (Aug 2025) ([Chrome blog](https://developer.chrome.com/blog/windows-uia-support-update?hl=en)); Firefox has a native UIA layer; Win32 EDIT/RichEdit, WPF, UWP/WinUI have TextPattern providers. Games generally do not; there the keystroke buffer is all we have, which is fine for a chat line.
2. **The rest of the visible text in the window** (the thread, the document above): the same TextPattern on the document element, `DocumentRange.GetText(4000)`, plus the `Name` of sibling text elements for chat apps that render messages as separate elements. Use it for the **cache and the logit bias** (§2.2), not as LM prefix: it keeps the prefill short and makes on-screen names suggestible without letting the LM parrot the other person.
3. **App name + window title as a topic tag.** Cheap and strong: "Outlook — Re: Devis" vs "World of Warcraft" vs "Discord — #raid". Use it to pick the **per-app profile**: α, thresholds, suggestion length, which n-gram sub-model (each app gets its own count table on top of the global one), the language prior (FR for the Outlook thread with a French subject, EN for the game). Do not put the title into the LM prompt unless it is clearly text (an email subject is; a file path is not).

### Privacy

- Never read a control whose `IsPassword` property is true ([UIA IsPasswordProperty](https://learn.microsoft.com/en-us/dotnet/api/system.windows.automation.automationelement.ispasswordproperty)); never read or learn in windows on a user blocklist (banking, password managers, terminals by default). Learn nothing from a field we did not type into.
- Everything stays on disk locally, encrypted with DPAPI, with a "forget this window / forget today / forget everything" command and a per-app learning toggle. The keystroke log is the most sensitive file on the machine; the research note on the hook should cover its handling.
- BridgeControl (cloud) never sees typing context automatically. Only the explicit translation hotkey sends text.

### Keeping it fast

- **Debounce** 40–80 ms after the last keystroke before asking the LM (the n-gram answers at once, so the current-word completion can show instantly and be *refined* by the LM a moment later). Smart Compose's p90 of 60 ms is the bar for "instant" ([1906.00080](https://ar5iv.arxiv.org/html/1906.00080)).
- **Cancel stale work**: one worker thread, one in-flight request; a new keystroke sets an abort flag the decode loop checks between tokens. Never queue.
- **One KV sequence per window**, kept warm: llama.cpp supports many sequences in one context; keep the 3–4 most recent windows as sequences (or save/restore slot state to RAM; llama-server does this with `--cache-ram`), so switching back to the email thread does not re-prefill. On a backspace or caret move, `llama_memory_seq_rm` to the common prefix and continue. Cold prefill only when the user lands in a new document, and it runs under the debounce while the n-gram covers.
- **Context budget**: 512 tokens per window keeps the KV cache at ~60 MB per sequence for Qwen3-0.6B (28 layers × 2 × 8 KV heads × 128 × 2 bytes ≈ 115 kB/token; estimate from the model card) and the cold prefill under a second on the CPU.

---

## 4. Quality gating

The product rule: **a wrong ghost text costs more than a missing one.** Every shipped system shows less than it could.

- **Calibrate**: the LM's softmax is over-confident out of the box. Fit one temperature on the user's own accept/reject log (temperature scaling: a single parameter, "often the most effective" calibration method, [Guo et al. 2017](https://arxiv.org/abs/1706.04599)). The accept/reject log is free: every shown suggestion is either taken or typed over.
- **Thresholds**: show the first word when its mixed probability `p ≥ τ₁` (start 0.5; Smart Compose and Copilot both pick the threshold from a target *show rate*, not a fixed value; [Copilot's CDHF](https://arxiv.org/abs/2306.04930) hides ghost text a learned model predicts will be rejected, estimated +7.2 % acceptance). Extend word by word while the running product stays ≥ τ₂ (start 0.3) and stop at sentence punctuation or at the per-app cap. Per-app caps: game chat 1–3 words, chat apps 1–5, email/documents up to end of sentence (Smart Compose caps at 15 tokens and only completes to punctuation).
- **How many words**: Apple shows mostly the current word; Smart Compose a clause. Start with: finish the current word always when confident, and offer up to 4 words beyond it; raise the cap in apps where the acceptance rate of long suggestions is high.
- **Never invent names**: a candidate token sequence that forms a capitalised word, an acronym, or a word outside both the EN and FR dictionaries is allowed **only** if it is in the personal lexicon (typed by the user before, with a count ≥ 2 or accepted once) or appears in the on-screen text of the current window. Otherwise cut the suggestion right before it. This is a string check after decoding, deterministic, zero cost. It also prevents a 0.6B model from hallucinating a surname in an email.
- **Mixed-language sanity**: if the n-gram's language guess for the current sentence disagrees with the LM's tokens (FR sentence, EN continuation), require τ₁ + 0.2. The two-monolingual-models-plus-switch idea in the code-switching literature ([2012.12543](https://arxiv.org/pdf/2012.12543)) is overkill; Qwen3 is natively bilingual and the per-app language prior does the rest.
- **Rendering and accepting** are in the hook/UI note; two constraints from this side: ghost text is drawn only after the gate passes, and the accept gesture must not be Tab (forms) or Right Arrow alone (moves the caret in every editor). Something like Ctrl+Right or a dedicated key with a per-app override.

---

## 5. Can the neural model help the correction side?

Yes, in a narrow, gated role; and no, the corrections must not depend on it for safety.

**What a small LM is good at**, at a word boundary (after space or punctuation), not per keystroke:

- **Rescoring real-word candidates** the deterministic engine already proposed: "their/there", "its/it's", FR "a/à", "ou/où", "ce/se", "la/là", "du/dû", accent restoration ("eleve" → "élève/élevé"). Score each candidate's tokens under the LM from the warm KV cache: k candidates × 2–3 tokens, batched = one forward pass of ~10 tokens ≈ **20–40 ms** on the 9800X3D for Qwen3-0.6B, **< 5 ms** for a 34M model (estimates). The correction applies only when the LM's log-odds margin exceeds a threshold *and* the deterministic engine had the candidate in its top-k. The LM never proposes a word by itself.
- **"Name or typo?" for unknown words**: features = capitalised, in personal lexicon, on screen, in either dictionary at edit distance 1–2, LM surprise of the word vs its nearest dictionary neighbour in context. A 20-feature logistic regression trained on the user's accept/undo log beats a neural judge here and is auditable. Apple's sentence-level model does this inside the transformer; we get the same effect with the LM as one feature.
- **Sentence-level grammar** (agreement, "les enfant"): possible with the 0.6B model but each check is a generation, 50–100 ms, and false positives are costly. Leave for a later version, as a suggestion (underline), never an automatic change.

**Why corrections stay deterministic**: the autocorrect edits the user's text *without asking*. A wrong edit is a betrayal and the user's #1 complaint about the iPhone. The deterministic engine is explainable (this candidate, this edit distance, this frequency), testable with fixed fixtures, and fast enough to run on the typing path. A neural score is none of those. So: **the neural model can veto or choose among deterministic candidates; it cannot create a correction, and anything it influences must be undoable with one key and must never touch a lexicon word.** The budget: ≤ 40 ms after the word boundary, otherwise the correction fires on the deterministic score alone and the LM result is dropped.

---

## 6. Recommendation: the hybrid, and a staged plan

### Architecture

```
keystroke hook ──► keystroke buffer (last 2k chars, per window)
                          │
          ┌───────────────┴────────────────┐
          ▼                                ▼
  deterministic correction           predictor (own thread)
  engine (other note)                  │
          │                 ┌──────────┼───────────────┐
          │                 ▼          ▼               ▼
          │         personal n-gram   neural LM       window context
          │         + trie + cache    Qwen3-0.6B      (UIA text, title,
          │         (µs, learns now)  via llama.cpp   app profile)
          │                 │          │               │
          │                 └────► mixer: α·p_ngram + (1−α)·p_LM, logit bias,
          │                        name whitelist, calibration, thresholds
          │                                │
          ▼                                ▼
   apply correction                  ghost text overlay (accept key)
          │                                │
          └──────► accept/reject + typed-text log ──► nightly job:
                   rebuild n-gram, re-fit α and temperature,
                   (v2.1) LoRA adapter, evaluate, swap or keep
```

**Deterministic/statistical**: keystroke buffer, n-gram/trie/cache, lexicon, name whitelist, thresholds, the whole correction engine.
**Neural**: one frozen Qwen3-0.6B (Q8_0 on desktop, Q4_K_M on laptops) through `llama-cpp-2`, CPU backend by default, Vulkan optional. Later an optional LoRA adapter.

**Why Qwen3-0.6B and not training our own first**: Apache-2.0; 119 languages with usable French; pure transformer so KV rollback is exact; GGUFs exist for every quant; 0.44B non-embedding parameters is the smallest open model I found with real French. Gemma 3 270M/1B is faster but its license is custom and its French at 1B scores at chance on Global-MMLU-Lite. LFM2 is faster still but hybrid and custom-licensed.

**Budgets**

| Item | Desktop (9800X3D) | Laptop (4 cores, no AVX-512) |
|---|---|---|
| n-gram completion after keystroke | < 0.1 ms | < 0.1 ms |
| LM ghost text, 4 words, warm cache | 50–80 ms after debounce | 150–300 ms |
| Cold prefill 300–512 tokens (window switch) | 0.4–1 s, hidden | 2–4 s, hidden; n-gram covers |
| Correction rescoring at word boundary | ≤ 40 ms | skipped if > 40 ms |
| RAM | ~0.7 GB model + 4 × 60 MB KV + 50 MB n-gram ≈ **1.0 GB** | Q4: ~0.45 GB + 2 × 60 MB ≈ **0.6 GB** |
| Disk | GGUF 640 MB (Q8) / 400 MB (Q4) + n-gram 50 MB + logs | same |
| Nightly job | n-gram rebuild < 1 min; LoRA 5–10 min GPU or 2–3 h CPU | n-gram only |

All latency figures are estimates (§1); RAM/disk from quant sizes (Qwen3.5-0.8B GGUFs run 310–812 MB, [TheStageAI](https://huggingface.co/TheStageAI/Qwen3.5-0.8B-GGUF); Qwen3-0.6B is a bit smaller).

### Staged plan

**v1 — no neural network.** Keystroke buffer; per-app personal word n-gram (orders 1–4, Kneser-Ney, Rust, in-memory + compact on disk) seeded with a small general EN+FR unigram/bigram list for current-word completion; recency cache; ghost text = current-word completion plus next word only when the n-gram's p ≥ 0.6; name whitelist; accept key; accept/reject log; per-app on/off; UIA reading of the window text for the cache and whitelist. Also make the user turn off Windows 10's own "Show text suggestions as I type" for the hardware keyboard, which would fight ours ([Microsoft](https://support.microsoft.com/windows/enable-text-suggestions-in-windows-0bf313ca-c992-4173-aa5f-8341d3953498)). Measure: show rate, acceptance rate, keystroke savings. This alone matches the iPhone on the user's own phrases and never lags.

**v2 — frozen LM behind the same interface.** `llama-cpp-2`, Qwen3-0.6B GGUF, one context with 4 sequences; the mixer; logit bias from lexicon + on-screen words; temperature from the v1 log; n-gram-draft + LM-verify speculation; correction rescoring at word boundaries (veto/choose only). **First task of v2 is `llama-bench -ngl 0` and a 300-token-prefill + 6-token-decode timing on this PC and on a laptop**, to replace every estimate in §1. Ship with "neural off" as a visible toggle.

**v2.1 — nightly LoRA**, only if v2's log shows the LM is the limiting factor (predictions rejected because they are generic, not because they are wrong). WSL2 + ROCm + PyTorch on the 7900 XT, or llama.cpp's CPU trainer; the evaluate-before-swap rule from §2.2.

**v3 — our own 30–50M EN+FR transformer**, trained WowHelper-style (PyTorch on the GPU, 1–3B tokens, 16–24k tokenizer, ~6 blocks × 512), hand-written Rust forward with a parity test, int8 weights ~40 MB, < 2 ms per token on one core. Do this only if v2 is too heavy for the laptop target or if the 0.6B model's cold prefill proves annoying. It can also *replace* the LM in the correction rescoring, where its speed matters more than its fluency.

---

## 7. Open questions

1. Real numbers: Qwen3-0.6B Q8/Q4 prefill and decode on the 9800X3D (CPU) and on the 7900 XT (Vulkan), and on one laptop. Everything in §1 is an estimate.
2. Does WSL2 + ROCm 6.4.x + PyTorch 2.6 actually drive the RX 7900 XT on Windows 10 22H2? AMD's matrix lists the card but not the OS; native Windows PyTorch-ROCm is Windows 11 only.
3. UIA coverage in the user's real apps: which of them give a working `GetCaretRange` / `GetSelection` (Discord, Outlook, Word, browsers yes; games no; what about the WoW client's chat and the Battle.net launcher?).
4. Where to draw ghost text in arbitrary apps and which accept key is safe everywhere (hook/UI note).
5. Qwen3.5-0.8B in llama.cpp once hybrid-state checkpointing (PR #25592) lands: worth the switch for French quality?
6. LFM Open License v1.0 exact commercial terms, if LFM2's speed ever becomes tempting.
7. How much general EN+FR replay data is needed to stop a nightly LoRA from drifting; to be measured on the user's own held-out weeks.
