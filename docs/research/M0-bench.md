# M0 — measured latency of Qwen3-0.6B (Q8_0) through llama.cpp on this PC

Date: 2026-12-03. Replaces the estimates in `SPEC.md` §3/§7 and `03-prediction-ml.md` §1/§6 with measurements. Raw data, scripts and the Rust spike live in `spikes/bench/` (`dl/` and `llm-rs/target/` are git-ignored).

## 1. What was measured with what

**Machine.** Windows 10 Home 22H2 (10.0.19045). AMD Ryzen 7 9800X3D, 8 cores / 16 threads, AVX-512 (VNNI, BF16, VBMI), 96 MB L3. 2 × 32 GB DDR5-5600. AMD Radeon RX 7900 XT 20 GB (driver 32.0.31041.1004) plus the CPU's integrated Radeon (unused; `-dev Vulkan0` pins the 7900 XT).

**llama.cpp.** Release **v1.1.0** (2026-11-26) carries no binaries itself; its `nightly-tag.txt` points to build **b12774**, whose assets were used. `llama-bench --version`: `1.1.0-dev (build 12774, commit 171527522), built with Clang 22.1.8 for Windows x86_64`.

| File | Size | SHA256 | Check |
|---|---|---|---|
| `llama-b12774-bin-win-cpu-x64.zip` | 25,288,075 | `44b70b20f3374eec3d16a002beceefef33cc3565678caeb3eea5f6cacba61836` | no published sum; `gh attestation verify --repo ggml-org/llama.cpp` passed |
| `llama-b12774-bin-win-vulkan-x64.zip` | 39,160,850 | `d29a16265d26ef7598209caaf1a544cbfa6abe2858c24b0ce4ae6bff87a76f22` | same, passed |
| `Qwen3-0.6B-Q8_0.gguf` (Qwen/Qwen3-0.6B-GGUF) | 639,446,688 | `9465e63a22add5354d9bb4b99e90117043c7124007664907259bd16d043bb031` | equals the Hugging Face LFS SHA256 |

The CPU zip ships one `ggml-cpu-<arch>.dll` per micro-architecture and picks at run time; on this CPU it loads `ggml-cpu-zen4.dll` (AVX-512). The **laptop proxy** is a copy of that folder with every CPU variant removed except `ggml-cpu-haswell.dll` (AVX2/FMA, no AVX-512), run with `-t 4`. The model reports 596 M parameters, 633 MB of tensors, 28 layers, 8 KV heads.

**Method.** `llama-bench -r 5` (5 timed repetitions per test after a warm-up) in each series; each series run 3 times; tables show the **median of the three per-run averages** plus the min..max spread. Two other agents were compiling Rust on the PC the whole time. `spikes/bench/run-series.ps1` samples `\Processor(_Total)\% Processor Time` for 5 s before every run and starts only below 15 %; the load it saw at each start was 8.5–14.7 % (median 11.5 %), after up to 16 retries of 20 s (log: `results/*-load.txt`). Load during a run was not controlled; the compiles were bursty, which explains the wider spreads on a few rows (marked in the tables by min..max).

Commands (model path abbreviated to `$M`, all run from the binary's own folder):

```
# CPU, main series (3 runs each)
llama-bench.exe -m $M -ngl 0 -p 64,300,512 -n 6,16 -t 4,8,16 -r 5 -o jsonl
# CPU, incremental typing: 300-token context already in the KV cache, then 1/2/4 new tokens or 6 decoded tokens
llama-bench.exe -m $M -ngl 0 -d 300 -p 1,2,4 -n 6 -t 4,8,16 -r 5 -o jsonl
# Vulkan, 7900 XT
llama-bench.exe -m $M -ngl 99 -dev Vulkan0 -p 64,300,512 -n 6,16 -t 8 -r 5 -o jsonl
llama-bench.exe -m $M -ngl 99 -dev Vulkan0 -d 300 -p 1,2,4 -n 6 -t 8 -r 5 -o jsonl
# Laptop proxy (haswell-only DLL folder)
llama-bench.exe -m $M -ngl 0 -p 64,300,512 -n 6,16 -t 4 -r 5 -o jsonl
llama-bench.exe -m $M -ngl 0 -d 300 -p 1,2,4 -n 6 -t 4 -r 5 -o jsonl
# Peak RAM (spikes/bench/measure-ram.ps1 polls the process every 20 ms)
llama-completion.exe -m $M -f prompt-512.txt -c 576 -n 16 -t 8 -no-cnv --temp 0 [--no-warmup] [-ngl 99 -dev Vulkan0]
```

`prompt-512.txt` is 514 tokens of mixed FR/EN chat text (`llama-tokenize`). This build has `-d/--n-depth`, so no server/`cache_prompt` workaround was needed. `pp N @d300` = prefill of N new tokens with 300 tokens already cached; `tg6 @d300` = 6 tokens generated one by one after a 300-token context.

## 2. Raw tables (medians of 3 runs; "ms per test" = tokens ÷ median t/s)

### CPU, AVX-512 build (`ggml-cpu-zen4.dll`)

| test | threads | median t/s | min..max t/s | ms per test | ms/token |
|---|---|---|---|---|---|
| pp64 | 4 | 456.2 | 448.6..471.9 | 140.3 | 2.19 |
| pp300 | 4 | 459.8 | 449.4..479.1 | 652.5 | 2.17 |
| pp512 | 4 | 452.4 | 417.5..462.2 | 1131.7 | 2.21 |
| tg6 | 4 | 68.4 | 64.4..69.1 | 87.7 | 14.62 |
| tg16 | 4 | 67.0 | 64.7..67.6 | 238.8 | 14.92 |
| pp64 | 8 | 560.8 | 560.1..580.9 | 114.1 | 1.78 |
| pp300 | 8 | 611.9 | 604.5..618.0 | **490.3** | 1.63 |
| pp512 | 8 | 618.4 | 617.3..620.8 | **827.9** | 1.62 |
| tg6 | 8 | 69.3 | 65.2..69.3 | 86.6 | 14.44 |
| tg16 | 8 | 71.2 | 68.3..72.6 | 224.6 | 14.04 |
| pp64 | 16 | 664.4 | 654.4..676.3 | 96.3 | 1.51 |
| pp300 | 16 | 700.5 | 684.6..706.3 | 428.3 | 1.43 |
| pp512 | 16 | 715.3 | 685.5..753.0 | 715.7 | 1.40 |
| tg6 | 16 | 55.1 | 54.9..60.1 | 108.9 | 18.15 |
| tg16 | 16 | 57.8 | 56.8..59.5 | 277.1 | 17.32 |

| test (300-token context cached) | threads | median t/s | min..max t/s | ms per test | ms/token |
|---|---|---|---|---|---|
| pp1 @d300 | 4 | 56.3 | 55.6..57.4 | 17.8 | 17.75 |
| pp2 @d300 | 4 | 90.0 | 65.6..90.8 | 22.2 | 11.11 |
| pp4 @d300 | 4 | 144.0 | 142.8..146.5 | 27.8 | 6.94 |
| tg6 @d300 | 4 | 57.7 | 55.6..58.2 | 104.0 | 17.34 |
| pp1 @d300 | 8 | 61.3 | 60.1..63.2 | **16.3** | 16.31 |
| pp2 @d300 | 8 | 109.1 | 107.8..110.4 | **18.3** | 9.17 |
| pp4 @d300 | 8 | 192.8 | 190.5..194.2 | **20.8** | 5.19 |
| tg6 @d300 | 8 | 63.3 | 57.8..63.6 | **94.8** | 15.80 |
| pp1 @d300 | 16 | 57.2 | 49.1..58.9 | 17.5 | 17.48 |
| pp2 @d300 | 16 | 95.6 | 71.7..97.4 | 20.9 | 10.46 |
| pp4 @d300 | 16 | 176.2 | 141.5..187.0 | 22.7 | 5.67 |
| tg6 @d300 | 16 | 53.4 | 47.9..54.7 | 112.4 | 18.74 |

### Vulkan, RX 7900 XT, `-ngl 99` (CPU threads irrelevant; 8 used)

| test | median t/s | min..max t/s | ms per test | ms/token |
|---|---|---|---|---|
| pp64 | 9825 | 6781..10070 | 6.5 | 0.10 |
| pp300 | 18146 | 13070..18756 | **16.5** | 0.06 |
| pp512 | 18997 | 15550..19435 | **27.0** | 0.05 |
| tg6 | 408.0 | 297.1..421.6 | 14.7 | 2.45 |
| tg16 | 397.0 | 300.6..414.3 | 40.3 | 2.52 |
| pp1 @d300 | 313.5 | 297.0..363.1 | **3.2** | 3.19 |
| pp2 @d300 | 511.7 | 510.0..538.3 | **3.9** | 1.95 |
| pp4 @d300 | 1146.9 | 967.2..1211.5 | 3.5 | 0.87 |
| tg6 @d300 | 376.9 | 371.5..390.4 | **15.9** | 2.65 |

The low ends of the Vulkan min..max ranges are run 1, where the driver was still compiling pipelines (see §4).

### Laptop proxy: AVX2 build (`ggml-cpu-haswell.dll`), 4 threads, same desktop

| test | median t/s | min..max t/s | ms per test | ms/token |
|---|---|---|---|---|
| pp64 | 337.2 | 322.5..342.2 | 189.8 | 2.97 |
| pp300 | 352.5 | 333.2..357.9 | **851.0** | 2.84 |
| pp512 | 347.4 | 319.3..354.5 | **1473.8** | 2.88 |
| tg6 | 65.1 | 60.4..67.2 | 92.2 | 15.36 |
| tg16 | 66.9 | 60.9..69.5 | 239.3 | 14.95 |
| pp1 @d300 | 57.0 | 48.7..57.1 | **17.5** | 17.54 |
| pp2 @d300 | 82.6 | 76.1..84.8 | **24.2** | 12.10 |
| pp4 @d300 | 127.1 | 115.1..148.2 | 31.5 | 7.87 |
| tg6 @d300 | 55.2 | 51.3..55.5 | **108.8** | 18.13 |

### Peak memory (llama-completion, 514-token prompt + 16 tokens, `n_ctx` rounded up by llama.cpp to 768)

| Build | Peak working set | Peak private bytes | Notes |
|---|---|---|---|
| CPU, 8 threads, ctx 768 | **794 MB** | 518 MB | model mmapped (633 MB, file-backed) + KV + compute buffers |
| CPU AVX2, 4 threads, ctx 768 | 794 MB | 518 MB | same |
| CPU, 8 threads, ctx 2048 (the spec's 4 × 512) | **934 MB** | 662 MB | KV for Qwen3-0.6B is 112 KB/token (28 layers × 8 KV heads × 128 × 2 × f16): 56 MB per 512 tokens |
| Vulkan `-ngl 99`, ctx 768 | **1040 MB host** | 1227 MB host | plus VRAM for weights (~0.63 GB) and KV; the AMD driver's host-side footprint is ~0.5 GB |

## 3. The numbers the spec needs

All CPU numbers below are the AVX-512 build unless marked. "Ghost text" = the pause-triggered suggestion: the 1–2 tokens typed since the last pass are appended to a warm 300-token KV cache, then 6 tokens (≈ 4 words) are decoded greedily.

| Quantity | Desktop CPU, 8 threads | Desktop CPU, 4 threads | Laptop proxy (AVX2, 4 thr.) | Vulkan, 7900 XT | Old estimate (03 §1/§6, SPEC §3) |
|---|---|---|---|---|---|
| **(a) Ghost text, 4 words after a warm context** (pp2@d300 + tg6@d300) | **113 ms** (18.3 + 94.8) | 126 ms | **133 ms** | **20 ms** (3.9 + 15.9) | 50–80 ms desktop; 150–300 ms laptop |
| **(b) One keystroke's update, 1 token @ 300 ctx** | **16.3 ms** | 17.8 ms | 17.5 ms | **3.2 ms** | 5–15 ms |
| (b') 2 tokens @ 300 ctx | 18.3 ms | 22.2 ms | 24.2 ms | 3.9 ms | |
| (b'') 4 tokens in one pass @ 300 ctx (draft verification) | 20.8 ms | 27.8 ms | 31.5 ms | 3.5 ms | 20–40 ms for rescoring |
| **(c) Cold prefill, 300 tokens** | **490 ms** | 653 ms | 851 ms | **16.5 ms** steady; 72–91 ms in a fresh process; ~1.5 s the first time ever (pipeline compile, then cached by the driver) | 0.4–0.7 s desktop; 2–4 s laptop |
| **(c) Cold prefill, 512 tokens** | **828 ms** | 1132 ms | 1474 ms | 27 ms | 0.4–1 s |
| Decode, per token (d0 / d300) | 14.4 / 15.8 ms | 14.6 / 17.3 ms | 15.4 / 18.1 ms | 2.5 / 2.65 ms | ~9 ms (Q8) |
| Peak process RAM, ctx 768 / 2048 | 0.79 / 0.93 GB working set | same | same | 1.0–1.2 GB host + ~0.7 GB VRAM | ~1.0 GB |
| Model load (mmap, warm disk cache) | 0.3–1.3 s | | | 0.5–0.9 s | |

Readings:

- **A single-token forward pass costs the same as one decode step (~16 ms), because both stream the full 633 MB of Q8 weights: 633 MB / 16 ms ≈ 40 GB/s of effective bandwidth.** That is the floor for anything on the CPU, per pass. It is why 16 threads do not help decode (they hurt it, −20 %) and why 4 threads lose nothing on decode and only 25 % on prefill. Use 8 threads for prefill, 4–8 for decode, never the SMT siblings.
- Because the pass is bandwidth-bound, **batching is almost free: 4 tokens in one pass cost 21 ms vs 16 ms for one, and 6 sequential decodes cost 95 ms.** The spec's "draft from the personal n-gram, verify with the LLM in one pass" (03 §1) turns a 113 ms suggestion into a ~21–25 ms one whenever the draft is right. It should be the default path, not a trick for later.
- **Q4_K_M should decode in roughly 10 ms/token on this CPU** (fewer bytes per pass). Not measured (only Q8_0 was downloaded); worth one run before the laptop target is decided.
- **The laptop proxy is weak.** Dropping AVX-512 on this desktop costs 23 % in prefill and nothing in decode, since decode is bound by the desktop's DDR5-5600. A real 4-core laptop differs mainly in memory bandwidth (DDR4-3200: about half) and clocks; expect decode of 25–35 ms/token and a 4-word ghost text of **200–350 ms** with Q8, less with Q4. The old 150–300 ms estimate is plausible but still unmeasured; a run on an actual laptop is still needed.
- Cold prefill of 300 tokens at 490 ms was estimated correctly; decode was estimated 40 % too fast (9 ms vs 14.4–15.8 ms) and the per-keystroke pass 2–3× too fast (5–15 vs 16–18 ms).

## 4. CPU or Vulkan for this batch-1, latency-bound use?

**Vulkan on the 7900 XT is 5× faster at decode, 5× at a one-token update and 30× at prefill**: a full 4-word suggestion in 20 ms, a keystroke update in 3 ms, a 512-token cold prefill in 27 ms. The CPU path at 8 threads (113 ms / 16 ms / 828 ms) also fits under the 300 ms debounce, but it occupies 8 cores for ~100 ms per suggestion and its cold prefill is visible if the user types right after switching windows.

Costs of Vulkan measured here: the process holds **1.0–1.2 GB of host RAM** (vs 0.8 GB for CPU) on top of ~0.7 GB VRAM; the **first run on a machine spends ~1.5 s compiling shader pipelines** (one-time, cached by the AMD driver; later process starts take 0.5–0.9 s to load and the first prefill 70–90 ms); and the run-to-run spread is wider (pp300 13 070..18 756 t/s) while the driver shares the GPU with whatever else is drawing. Not measured: behaviour while a game runs on the same GPU, and the integrated Radeon (`Vulkan1`, 32 GB shared), which would be the laptop-iGPU proxy.

**Verdict.** Keep the CPU backend as the always-works default (SPEC §7 stands), but Vulkan is not a minor option: on a machine with a discrete GPU it removes the latency question entirely. Detect a discrete Vulkan device at first start and offer it in one click; run the one-time pipeline warm-up in the background at install, not at the first keystroke. On the CPU, make draft-and-verify the normal path so that most suggestions cost one pass (~21 ms) instead of seven.

## 5. `llama-cpp-2` on this PC

- Latest on crates.io: `llama-cpp-2` / `llama-cpp-sys-2` **0.1.161** (published 2026-11-03). Spike: `spikes/bench/llm-rs` (loads the model, prefills 300 tokens, decodes 6 tokens, prints timings). Built with `cargo build --release`, `CMAKE` pointing at the Build Tools' CMake 3.31.6 and `RUSTFLAGS=-C target-cpu=native`.
- **Result: does not build yet.** The sys crate's `build.rs` runs **bindgen 0.72.1 at build time** (`bindgen::Builder::default()`, `include!(OUT_DIR/bindings.rs)`), which needs `libclang.dll`/`clang.dll`: `Unable to find libclang ... set the LIBCLANG_PATH environment variable`. There is **no libclang on this PC**: the Build Tools' `VC\Tools\Llvm` only has `clang-format` and `clang-tidy` (the formatting component), not the "C++ Clang Compiler for Windows" component; nothing under Program Files, AppData, scoop or chocolatey. The build never reached the CMake/MSVC step, so that part is untested (MSVC 14.44 + CMake 3.31 are what llama.cpp's own Windows CI uses, so it is low risk). Nothing was installed. Log: `spikes/bench/results/llm-rs-build.log`.
- **What would be needed, either of:**
  1. A libclang: the VS Build Tools component *C++ Clang Compiler for Windows* (`Microsoft.VisualStudio.Component.VC.Llvm.Clang`, puts `libclang.dll` in `VC\Tools\Llvm\x64\bin`) or an LLVM release zip, then `LIBCLANG_PATH=<that bin dir>`. A dev-machine-only requirement; the shipped binary does not need it.
  2. Wait for / pin the next crate version. Upstream PR **utilityai/llama-cpp-rs #1111** (merged 2026-11-04, after 0.1.161 was cut) "Run `bindgen` when updating `llama.cpp` instead of at build time": `main` now ships pre-generated `src/llama.rs`, `ggml.rs`, `gguf.rs`, `common.rs`, `mtmd.rs` and has no bindgen build-dependency. A `git` dependency on `main` would build without libclang today; not tried here because it clones the full llama.cpp submodule, which was not among the approved downloads.
- Two build facts that matter for shipping, read from `build.rs`:
  - **The CPU instruction set follows Rust's target features.** Without `-C target-cpu=native` (or explicit `+avx2,+fma,+f16c,+avx512…`) the build sets `GGML_NATIVE=OFF` and no `GGML_AVX*` flags, i.e. SSE2-only kernels, several times slower than the tables above. For a binary that must run on laptops, the right choice is the `dynamic-backends` feature (`GGML_BACKEND_DL` + `GGML_CPU_ALL_VARIANTS`, exactly what the official zip does), which builds one DLL per micro-architecture and dispatches at run time. That means shipping those DLLs beside the exe.
  - The `vulkan` feature requires `VULKAN_SDK` at build time (not set here). The default `openmp` feature maps to MSVC's OpenMP on this toolchain.

## 6. What this changes in `SPEC.md` (not edited; for the author)

1. **§3, row "Is it the fastest way…"**: replace "estimated 50–80 ms for a 4-word suggestion on the 9800X3D, ~1 GB RAM" with: measured **113 ms on the CPU (8 threads), 20 ms on the 7900 XT via Vulkan; 0.8 GB RAM for one 768-token context, 0.93 GB for 2048 tokens; Vulkan 1.0–1.2 GB host + 0.7 GB VRAM**. Drop "Estimates; M0 measures them". The conclusion holds: 113 ms is invisible behind the 300 ms pause.
2. **§7 Engine v2**: "on the CPU by default (Vulkan optional)" stays, but add: Vulkan is 5–30× faster on a discrete GPU; detect and offer it; warm its pipelines once in the background. Add the measured per-keystroke cost (16 ms per pass on the CPU, 3 ms on Vulkan) as the budget for KV updates, and make **n-gram-draft + one-pass LM verify (21 ms for 4 tokens)** the primary path rather than a later optimisation.
3. **Threads**: fix `n_threads_batch = 8` (physical cores), `n_threads = 4–8`; never 16.
4. **Laptop**: the proxy on this desktop gives ≥ 133 ms; a real laptop is still expected at 200–350 ms with Q8 and is **unmeasured**. Keep the laptop row as an open item and test Q4_K_M (expected ~10 ms/token here). v3 (own 30–50 M model) is still the answer only if a real laptop fails the budget.
5. **03 §1 latency table and §6 budget table**: replace the five rows with the §3 table above; cold prefill 300 = 0.49 s (estimate confirmed), 512 = 0.83 s; decode 14.4–15.8 ms/token; KV = 56 MB per 512 tokens (matches the "60 MB" used in the RAM budget).
6. **Correction rescoring (03 §5, SPEC §3 "within 40 ms")**: feasible only as one batched pass: 4 candidates × 2–3 tokens ≈ 8–12 tokens in one pass ≈ 25–30 ms on the CPU; sequential passes would blow the 40 ms budget.
7. **Build/packaging (SPEC §12)**: `llama-cpp-2` currently needs libclang on the dev machine until the post-#1111 release ships; the shipped app must use `dynamic-backends` (per-arch CPU DLLs) or it will run SSE2 kernels on every machine; the Vulkan feature needs the Vulkan SDK on the build machine.
8. **Pin the runtime**: llama.cpp v1.1.0 / b12774 deprecates `llama_batch` in favour of `llama_batch_ext`; the crate's vendored llama.cpp (v0.9.0 on `main`) is older. Expect API churn between the two over the next months.
