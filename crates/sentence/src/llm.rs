//! The language model behind the second look: `Lm` (tokenise, and give the log-probability of
//! every token of several continuations of one shared prefix) and its llama.cpp implementation.
//!
//! `Llama` loads the prebuilt `llama.dll` at run time (the official llama.cpp Windows build that
//! M0 measured, one `ggml-cpu-<arch>.dll` per micro-architecture picked at run time) and calls
//! its C API directly. Why not the `llama-cpp-2` crate: 0.1.161 runs bindgen at build time and
//! this PC has no libclang (docs/research/M0-bench.md §5, M3-sentence.md §2). Everything that
//! touches the DLL is in this file; swapping the backend means writing another `Lm`.
//!
//! How a call is made cheap: the prefix stays in the KV cache as sequence 0 (only the tokens that
//! changed since the last call are decoded), each variant is sequence 1..n sharing those cells,
//! and all variants go through the model in one pass, together with the new prefix tokens
//! (measured here: about 16 ms for the pass plus 1.5 to 2 ms per token, and 0.7 ms per token
//! whose logits are read; one pass per variant costs twice as much).
//! Pure parts (tested): `log_prob`, `common_prefix`.

use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};

pub type Token = i32;

/// What the reviewer needs from a language model.
pub trait Lm {
    /// The tokens of `text` (no special tokens added).
    fn tokenize(&self, text: &str) -> Vec<Token>;

    /// For each variant, ln P(token | prefix, earlier tokens of the variant) per token.
    /// `prefix` must not be empty.
    fn score(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String>;

    /// The token every text starts with (so the first word has something before it).
    fn start_token(&self) -> Token;

    /// `score` for a prefix that is not the one the model keeps between calls (another opening
    /// line, a shorter text): a model with a cache leaves it as it is.
    fn score_aside(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        self.score(prefix, variants)
    }

    /// True when `score_next` runs in O(1) shared-prefix cost (single token pass, no variant forks).
    fn has_fast_next(&self) -> bool {
        false
    }

    /// Log-probabilities `ln P(t | prefix)` for each `t` in `tokens`.
    fn score_next(&mut self, prefix: &[Token], tokens: &[Token]) -> Result<Vec<f32>, String> {
        let variants: Vec<Vec<Token>> = tokens.iter().map(|&t| vec![t]).collect();
        Ok(self.score(prefix, &variants)?.into_iter().map(|r| r.into_iter().next().unwrap_or(f32::NEG_INFINITY)).collect())
    }
}

/// Tokens per micro-batch (llama's `n_ubatch`): what the compute buffer is sized for.
pub const UBATCH: u32 = 64;

/// e^x for x <= 0, within 3e-6 of the true value (relative). No library call, so the loop over
/// the 152k logits of one position can be vectorised.
#[inline(always)]
fn exp_neg(x: f32) -> f32 {
    // e^x = 2^y, y = n + f with n the nearest integer below or at y + 0.5 and f in (-0.5, 0.5]
    let y = x.max(-80.0) * std::f32::consts::LOG2_E;
    let n = (y - 0.5) as i32;
    let f = (y - n as f32) * std::f32::consts::LN_2;
    let p = 1.0 + f * (1.0 + f * (0.5 + f * (1.0 / 6.0 + f * (1.0 / 24.0 + f * (1.0 / 120.0 + f * (1.0 / 720.0))))));
    p * f32::from_bits(((n + 127) as u32) << 23)
}

/// `max + ln(sum exp(x - max))` over `logits`, computed once so multiple tokens can be read in O(1).
/// With AVX2 when the CPU has it (chosen at run time; no FMA, so the rounding and the result
/// are the same to the bit on every CPU).
pub fn log_softmax_norm(logits: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        use std::sync::OnceLock;
        static AVX2: OnceLock<bool> = OnceLock::new();
        if *AVX2.get_or_init(|| std::arch::is_x86_feature_detected!("avx2")) {
            // SAFETY: the CPU has AVX2 (checked just above).
            return unsafe { norm_avx2(logits) };
        }
    }
    norm_body(logits)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn norm_avx2(logits: &[f32]) -> f32 {
    norm_body(logits)
}

#[inline(always)]
fn norm_body(logits: &[f32]) -> f32 {
    let mut max_acc = [f32::NEG_INFINITY; 8];
    let (lanes, rest) = logits.as_chunks::<8>();
    for lane in lanes {
        for i in 0..8 {
            if lane[i] > max_acc[i] {
                max_acc[i] = lane[i];
            }
        }
    }
    let mut max = max_acc.into_iter().fold(f32::NEG_INFINITY, f32::max);
    for &v in rest {
        if v > max {
            max = v;
        }
    }
    let cut = max - 22.0;
    let mut sum = 0.0f64;
    for block in logits.chunks(4096) {
        let mut acc = [0.0f32; 8];
        let (lanes, rest) = block.as_chunks::<8>();
        // (branch-free, so the compiler vectorises it: a select, not a jump, per logit. The same
        // terms in the same order as a skip of the values under `cut`: the result is identical
        // to the bit, 0.47 ms -> see `the_norm_is_fast_and_identical_to_the_branchy_one`)
        for lane in lanes {
            for i in 0..8 {
                let e = exp_neg(lane[i] - max);
                acc[i] += if lane[i] > cut { e } else { 0.0 };
            }
        }
        let rest: f32 = rest.iter().filter(|&&v| v > cut).map(|v| exp_neg(v - max)).sum();
        sum += (acc.iter().sum::<f32>() + rest) as f64;
    }
    max + sum.ln() as f32
}

/// ln softmax(logits)[token].
pub fn log_prob(logits: &[f32], token: Token) -> f32 {
    let Some(&x) = logits.get(token as usize) else { return f32::NEG_INFINITY };
    x - log_softmax_norm(logits)
}

/// Length of the common prefix of two token lists.
pub fn common_prefix(a: &[Token], b: &[Token]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

/// Where the model and the llama.cpp DLLs are, and how to run them.
#[derive(Clone, Debug)]
pub struct LlamaConfig {
    /// The folder holding `llama.dll`, `ggml.dll`, `ggml-base.dll` and the `ggml-cpu-*.dll` files.
    pub dll_dir: PathBuf,
    /// The GGUF model file.
    pub model: PathBuf,
    /// Context size in tokens (prefix + the longest variant).
    pub n_ctx: u32,
    /// Sequences: 1 for the prefix + this many variants per pass.
    pub max_variants: u32,
    /// Threads (M0: 8 on this PC, never the SMT siblings).
    pub threads: i32,
    /// One pass for all variants (false: one pass per variant, the slow reference path).
    pub batched: bool,
    /// Layers given to a GPU backend when the DLL folder has one (`ggml-vulkan.dll`). None: the
    /// library's default (all of them); Some(0): the CPU, whatever the folder holds.
    pub gpu_layers: Option<i32>,
    /// Let llama.cpp write its own log to stderr (which backend and device it uses).
    pub verbose: bool,
}

impl LlamaConfig {
    pub fn new(dll_dir: impl Into<PathBuf>, model: impl Into<PathBuf>) -> LlamaConfig {
        LlamaConfig { dll_dir: dll_dir.into(), model: model.into(), n_ctx: 512, max_variants: 8, threads: 8, batched: true, gpu_layers: None, verbose: false }
    }
}

// --- the C API, as far as this crate uses it (llama.h; Win64 passes and returns the two
// parameter structs through pointers, so they are opaque byte blocks here) ----------------------

#[repr(C, align(8))]
struct ParamBlock([u8; 1024]);

#[repr(C)]
struct LlamaBatch {
    n_tokens: i32,
    token: *mut Token,
    embd: *mut f32,
    pos: *mut i32,
    n_seq_id: *mut i32,
    seq_id: *mut *mut i32,
    logits: *mut i8,
}

type LogCallback = unsafe extern "C" fn(level: i32, text: *const c_char, user: *mut c_void);

struct Api {
    backend_init: unsafe extern "C" fn(),
    log_set: unsafe extern "C" fn(Option<LogCallback>, *mut c_void),
    model_default_params: unsafe extern "C" fn(*mut ParamBlock) -> *mut ParamBlock,
    model_load_from_file: unsafe extern "C" fn(*const c_char, *const ParamBlock) -> *mut c_void,
    model_free: unsafe extern "C" fn(*mut c_void),
    model_get_vocab: unsafe extern "C" fn(*const c_void) -> *const c_void,
    vocab_n_tokens: unsafe extern "C" fn(*const c_void) -> i32,
    vocab_nl: unsafe extern "C" fn(*const c_void) -> Token,
    context_default_params: unsafe extern "C" fn(*mut ParamBlock) -> *mut ParamBlock,
    init_from_model: unsafe extern "C" fn(*mut c_void, *const ParamBlock) -> *mut c_void,
    free: unsafe extern "C" fn(*mut c_void),
    n_ctx: unsafe extern "C" fn(*const c_void) -> u32,
    n_ctx_seq: unsafe extern "C" fn(*const c_void) -> u32,
    n_batch: unsafe extern "C" fn(*const c_void) -> u32,
    n_seq_max: unsafe extern "C" fn(*const c_void) -> u32,
    set_n_threads: unsafe extern "C" fn(*mut c_void, i32, i32),
    tokenize: unsafe extern "C" fn(*const c_void, *const c_char, i32, *mut Token, i32, bool, bool) -> i32,
    token_to_piece: unsafe extern "C" fn(*const c_void, Token, *mut c_char, i32, i32, bool) -> i32,
    decode: unsafe extern "C" fn(*mut c_void, *const LlamaBatch) -> i32,
    get_logits_ith: unsafe extern "C" fn(*mut c_void, i32) -> *mut f32,
    get_memory: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    memory_clear: unsafe extern "C" fn(*mut c_void, bool),
    memory_seq_rm: unsafe extern "C" fn(*mut c_void, i32, i32, i32) -> bool,
    memory_seq_cp: unsafe extern "C" fn(*mut c_void, i32, i32, i32, i32),
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x8;

fn load_library(path: &Path) -> Result<*mut c_void, String> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated path that outlives the call.
    let h = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if h.is_null() { Err(format!("cannot load {}: {}", path.display(), std::io::Error::last_os_error())) } else { Ok(h) }
}

fn symbol(module: *mut c_void, name: &str) -> Result<*mut c_void, String> {
    let c = CString::new(name).map_err(|e| e.to_string())?;
    // SAFETY: `module` came from LoadLibraryExW and `c` is NUL-terminated.
    let p = unsafe { GetProcAddress(module, c.as_ptr()) };
    if p.is_null() { Err(format!("{name} is missing from the llama.cpp DLLs (another version?)")) } else { Ok(p) }
}

/// The C function `name` of `module` as a function pointer of type `T`.
///
/// # Safety
/// `T` must be the `unsafe extern "C" fn` type matching the function's declaration in llama.h.
unsafe fn function<T: Copy>(module: *mut c_void, name: &str) -> Result<T, String> {
    let p = symbol(module, name)?;
    assert_eq!(size_of::<T>(), size_of::<*mut c_void>());
    // SAFETY: a function pointer and a data pointer have the same size and representation on
    // Windows; the caller vouches for the signature.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&p) })
}

macro_rules! sym {
    ($module:expr, $name:literal) => {
        // SAFETY: the field this is stored in declares the signature llama.h gives the function.
        unsafe { function($module, $name) }?
    };
}

unsafe extern "C" fn quiet_log(_level: i32, _text: *const c_char, _user: *mut c_void) {}

/// Offsets inside `llama_context_params` (llama.h of the build this was written against;
/// `Llama::load` checks every one of them against the context's getters and refuses a mismatch).
const MODEL_N_GPU_LAYERS: usize = 16;
const CTX_N_CTX: usize = 0;
const CTX_N_BATCH: usize = 4;
const CTX_N_UBATCH: usize = 8;
const CTX_N_SEQ_MAX: usize = 12;
/// The six booleans near the end (embeddings, offload_kqv, no_perf, op_offload, swa_full,
/// kv_unified) with their defaults and two bytes of padding; searched in this range.
const CTX_BOOLS_FROM: usize = 112;
const CTX_BOOLS_TO: usize = 256;
const CTX_BOOLS_DEFAULT: [u8; 8] = [0, 1, 1, 1, 1, 0, 0, 0];

/// Qwen3-0.6B (or any GGUF causal model) through llama.cpp.
pub struct Llama {
    api: Api,
    model: *mut c_void,
    ctx: *mut c_void,
    vocab: *const c_void,
    n_vocab: usize,
    n_ctx: usize,
    n_batch: usize,
    max_variants: usize,
    batched: bool,
    /// New prefix tokens ride in the variants' pass (false after the library refused it once).
    share_new_prefix: bool,
    start: Token,
    /// The tokens of sequence 0 now in the KV cache, from position 0.
    cached: Vec<Token>,
    /// Tokens decoded since `load` (prefix updates + variants), for the bench.
    pub decoded_tokens: u64,
    /// Seconds spent inside llama_decode, and turning logits into log-probabilities.
    pub decode_s: f64,
    pub logprob_s: f64,
}

impl Llama {
    pub fn load(cfg: &LlamaConfig) -> Result<Llama, String> {
        // The OpenMP runtime the CPU backend ships with (libomp.dll) keeps its worker threads
        // busy-waiting 200 ms after every pass: 1.6 s of CPU for a 26 ms prediction on 8 threads.
        // 2 ms keeps the threads awake between the passes of one look (34 ms with 4 threads,
        // 0.13 s of CPU; 0 ms puts them to sleep between passes: 44 ms). Read when the runtime
        // starts, at the first pass; a value set by the user stays.
        if std::env::var_os("KMP_BLOCKTIME").is_none() {
            // SAFETY: Windows keeps the environment behind a lock in the OS; nothing in this
            // process reads it through a pointer kept from before.
            unsafe { std::env::set_var("KMP_BLOCKTIME", "2") };
        }
        let dir = cfg.dll_dir.canonicalize().map_err(|e| format!("{}: {e}", cfg.dll_dir.display()))?;
        // (\\?\ paths make LoadLibrary's dependency search fail on some builds: use the plain form)
        let dir = PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\").to_string());
        let ggml = load_library(&dir.join("ggml.dll"))?;
        let lib = load_library(&dir.join("llama.dll"))?;
        let api = Api {
            backend_init: sym!(lib, "llama_backend_init"),
            log_set: sym!(lib, "llama_log_set"),
            model_default_params: sym!(lib, "llama_model_default_params"),
            model_load_from_file: sym!(lib, "llama_model_load_from_file"),
            model_free: sym!(lib, "llama_model_free"),
            model_get_vocab: sym!(lib, "llama_model_get_vocab"),
            vocab_n_tokens: sym!(lib, "llama_vocab_n_tokens"),
            vocab_nl: sym!(lib, "llama_vocab_nl"),
            context_default_params: sym!(lib, "llama_context_default_params"),
            init_from_model: sym!(lib, "llama_init_from_model"),
            free: sym!(lib, "llama_free"),
            n_ctx: sym!(lib, "llama_n_ctx"),
            n_ctx_seq: sym!(lib, "llama_n_ctx_seq"),
            n_batch: sym!(lib, "llama_n_batch"),
            n_seq_max: sym!(lib, "llama_n_seq_max"),
            set_n_threads: sym!(lib, "llama_set_n_threads"),
            tokenize: sym!(lib, "llama_tokenize"),
            token_to_piece: sym!(lib, "llama_token_to_piece"),
            decode: sym!(lib, "llama_decode"),
            get_logits_ith: sym!(lib, "llama_get_logits_ith"),
            get_memory: sym!(lib, "llama_get_memory"),
            memory_clear: sym!(lib, "llama_memory_clear"),
            memory_seq_rm: sym!(lib, "llama_memory_seq_rm"),
            memory_seq_cp: sym!(lib, "llama_memory_seq_cp"),
        };
        let load_backends: unsafe extern "C" fn(*const c_char) = sym!(ggml, "ggml_backend_load_all_from_path");
        let dir_c = CString::new(dir.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let model_c = CString::new(cfg.model.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        let n_seq = cfg.max_variants.max(1) + 1;
        let n_batch = cfg.n_ctx.max(64);

        // SAFETY: the functions are llama.h's, called as documented there: log callback first,
        // backends loaded from the DLL folder, parameter blocks filled by the library itself
        // (the blocks are larger than any version's struct), pointers checked before use.
        let (model, ctx, unified) = unsafe {
            if !cfg.verbose {
                (api.log_set)(Some(quiet_log), std::ptr::null_mut());
            }
            load_backends(dir_c.as_ptr());
            (api.backend_init)();
            let mut mp = ParamBlock([0; 1024]);
            (api.model_default_params)(&mut mp);
            if let Some(n) = cfg.gpu_layers {
                // (n_gpu_layers follows two pointers; written only where the library's default
                // stands: 999 in older builds, -1 "all" in newer ones)
                let now = i32::from_le_bytes([mp.0[MODEL_N_GPU_LAYERS], mp.0[MODEL_N_GPU_LAYERS + 1], mp.0[MODEL_N_GPU_LAYERS + 2], mp.0[MODEL_N_GPU_LAYERS + 3]]);
                if now != 999 && now != -1 {
                    return Err(format!("llama.dll does not have the model parameter layout this crate was written for (n_gpu_layers reads {now})"));
                }
                mp.0[MODEL_N_GPU_LAYERS..MODEL_N_GPU_LAYERS + 4].copy_from_slice(&n.to_le_bytes());
            }
            let model = (api.model_load_from_file)(model_c.as_ptr(), &mp);
            if model.is_null() {
                return Err(format!("cannot load the model {}", cfg.model.display()));
            }
            let mut cp = ParamBlock([0; 1024]);
            (api.context_default_params)(&mut cp);
            let put = |cp: &mut ParamBlock, at: usize, v: u32| cp.0[at..at + 4].copy_from_slice(&v.to_le_bytes());
            put(&mut cp, CTX_N_CTX, cfg.n_ctx);
            put(&mut cp, CTX_N_BATCH, n_batch);
            // (the compute buffer is sized for one micro-batch: 64 tokens, not 512. A look sends
            // at most a few dozen; a longer batch, the text read at the first look, is split
            // into micro-batches by llama itself. About 260 MB less RAM or VRAM.)
            put(&mut cp, CTX_N_UBATCH, UBATCH.min(n_batch));
            put(&mut cp, CTX_N_SEQ_MAX, n_seq);
            // One KV buffer for all sequences, so a variant shares the prefix's cells instead of
            // copying them. Set only when the block looks like the struct this was written for.
            // The six booleans sit after the callbacks, whose number differs between builds:
            // found by their default values, and the result is checked below (n_ctx_seq).
            let bools = (CTX_BOOLS_FROM..CTX_BOOLS_TO).step_by(8).find(|&at| cp.0[at..at + 8] == CTX_BOOLS_DEFAULT);
            if let Some(at) = bools {
                cp.0[at + 5] = 1;
            }
            let unified = bools.is_some();
            let ctx = (api.init_from_model)(model, &cp);
            if ctx.is_null() {
                (api.model_free)(model);
                return Err("cannot create the llama context".to_string());
            }
            (model, ctx, unified)
        };
        // SAFETY: `ctx` and `model` are live; the getters only read.
        let (got_ctx, got_seq_ctx, got_batch, got_seq, vocab, n_vocab, nl) = unsafe {
            (api.set_n_threads)(ctx, cfg.threads, cfg.threads);
            let vocab = (api.model_get_vocab)(model);
            ((api.n_ctx)(ctx), (api.n_ctx_seq)(ctx), (api.n_batch)(ctx), (api.n_seq_max)(ctx), vocab, (api.vocab_n_tokens)(vocab), (api.vocab_nl)(vocab))
        };
        let mut me = Llama {
            api,
            model,
            ctx,
            vocab,
            n_vocab: n_vocab.max(0) as usize,
            n_ctx: got_seq_ctx as usize,
            n_batch: got_batch as usize,
            max_variants: (got_seq as usize).saturating_sub(1),
            batched: cfg.batched,
            share_new_prefix: true,
            start: nl,
            cached: Vec::new(),
            decoded_tokens: 0,
            decode_s: 0.0,
            logprob_s: 0.0,
        };
        if got_ctx < cfg.n_ctx || got_batch != n_batch || got_seq != n_seq || me.n_vocab == 0 {
            return Err(format!(
                "llama.dll does not have the parameter layout this crate was written for (asked n_ctx {} n_batch {n_batch} n_seq_max {n_seq}, got {got_ctx} / {got_batch} / {got_seq})",
                cfg.n_ctx
            ));
        }
        if !unified || got_seq_ctx != got_ctx {
            // (per-sequence buffers: sharing a prefix would copy it; fall back to one pass per variant)
            me.batched = false;
            me.max_variants = 1;
        }
        // (documents are separated by <|endoftext|> in the model's training text; a model
        // without that token starts from a newline)
        let eot = me.tokenize_special("<|endoftext|>");
        if eot.len() == 1 {
            me.start = eot[0];
        }
        Ok(me)
    }

    /// One pass for all variants (false after a fallback to per-sequence buffers).
    /// The prefix's new tokens and its last token are decoded once for all variants (false
    /// once this library refused it: one more pass per look).
    pub fn shares_prefix(&self) -> bool {
        self.share_new_prefix
    }

    pub fn is_batched(&self) -> bool {
        self.batched
    }

    pub fn n_ctx(&self) -> usize {
        self.n_ctx
    }

    fn tokenize_with(&self, text: &str, special: bool) -> Vec<Token> {
        if text.is_empty() {
            return Vec::new();
        }
        let mut out = vec![0 as Token; text.len() + 8];
        // SAFETY: the text pointer and length describe `text`; `out` has room for one token per
        // byte plus slack, and the call reports how many it wrote (negative: the needed count).
        let n = unsafe { (self.api.tokenize)(self.vocab, text.as_ptr() as *const c_char, text.len() as i32, out.as_mut_ptr(), out.len() as i32, false, special) };
        out.truncate(n.max(0) as usize);
        out
    }

    fn tokenize_special(&self, text: &str) -> Vec<Token> {
        self.tokenize_with(text, true)
    }

    /// The text of one token (for dumps).
    pub fn piece(&self, token: Token) -> String {
        let mut buf = [0u8; 64];
        // SAFETY: `buf` is 64 bytes and the call writes at most that many.
        let n = unsafe { (self.api.token_to_piece)(self.vocab, token, buf.as_mut_ptr() as *mut c_char, buf.len() as i32, 0, true) };
        String::from_utf8_lossy(&buf[..n.clamp(0, 64) as usize]).into_owned()
    }

    /// Forget the cached prefix (a new document).
    pub fn reset(&mut self) {
        // SAFETY: `ctx` is live.
        unsafe { (self.api.memory_clear)((self.api.get_memory)(self.ctx), false) };
        self.cached.clear();
    }

    /// Predict the top next word (and optional 2-word continuation) reusing sequence 0's KV cache.
    pub fn predict_next(&mut self, prefix: &[Token], max_words: usize, top_k: usize) -> Result<Vec<(String, f32)>, String> {
        if top_k == 0 {
            return Ok(Vec::new());
        }
        let Some((&last, keep)) = prefix.split_last() else { return Err("empty prefix".to_string()) };
        if prefix.len() + 4 > self.n_ctx {
            return Err(format!("{} tokens do not fit the context of {}", prefix.len(), self.n_ctx));
        }
        self.trim_prefix(keep);
        if keep.len() - self.cached.len() + 1 > self.n_batch {
            self.sync_prefix(keep)?;
        }
        let have = self.cached.len();
        let mut items: Vec<(Token, i32, i32, i32, bool)> = (have..keep.len()).map(|i| (keep[i], i as i32, 0, 0, false)).collect();
        let last_idx = items.len();
        items.push((last, keep.len() as i32, 0, 0, true));
        if let Err(e) = self.decode(&items) {
            self.reset();
            return Err(e);
        }
        self.cached.extend_from_slice(&keep[have..]);
        self.cached.push(last);

        let n_keep = top_k.clamp(12, 32);
        let mut top: Vec<(f32, Token)> = Vec::with_capacity(n_keep + 1);
        let norm = {
            let logits = self.logits(last_idx)?;
            let norm = log_softmax_norm(logits);
            for (i, &v) in logits.iter().enumerate() {
                if !v.is_finite() {
                    continue;
                }
                if top.len() < n_keep || v > top.last().unwrap().0 {
                    let pos = top.partition_point(|&(x, _)| x > v);
                    top.insert(pos, (v, i as Token));
                    if top.len() > n_keep {
                        top.pop();
                    }
                }
            }
            norm
        };

        let valid_word = |s: &str, max_len: usize| {
            let n = s.chars().count();
            (2..=max_len).contains(&n) && s.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '’' || c == '-') && s.chars().next().is_some_and(|c| c.is_alphabetic())
        };

        let mut cands: Vec<(String, f32, Token)> = Vec::with_capacity(top_k);
        let mut seen: Vec<String> = Vec::with_capacity(top_k);
        for (logit, tok) in top {
            let p = (logit - norm).exp();
            if p < 0.12 {
                break;
            }
            let piece = self.piece(tok);
            let Some(rest) = piece.strip_prefix(' ') else { continue };
            if !valid_word(rest, 24) {
                continue;
            }
            let lc = rest.to_lowercase();
            if seen.contains(&lc) {
                continue;
            }
            seen.push(lc);
            cands.push((rest.to_string(), p, tok));
            if cands.len() >= top_k {
                break;
            }
        }

        if max_words >= 2
            && let Some((w1, p1, tok1)) = cands.first().cloned()
            && p1 >= 0.45
        {
            // SAFETY: `ctx` is live; sequence 0 holds `0..prefix.len()`, sequence 1 is temporary.
            let mem = unsafe { (self.api.get_memory)(self.ctx) };
            unsafe { (self.api.memory_seq_cp)(mem, 0, 1, 0, prefix.len() as i32) };
            let decoded = self.decode(&[(tok1, prefix.len() as i32, 1, 1, true)]);
            let best_next = if decoded.is_ok() {
                if let Ok(logits2) = self.logits(0) {
                    let norm2 = log_softmax_norm(logits2);
                    let mut best_v = f32::NEG_INFINITY;
                    let mut best_t: Option<Token> = None;
                    for (i, &v) in logits2.iter().enumerate() {
                        if v > best_v {
                            best_v = v;
                            best_t = Some(i as Token);
                        }
                    }
                    best_t.map(|t2| (t2, (best_v - norm2).exp()))
                } else {
                    None
                }
            } else {
                None
            };
            // SAFETY: remove temporary sequence 1.
            unsafe { (self.api.memory_seq_rm)(mem, 1, -1, -1) };
            if let Some((t2, p2)) = best_next
                && p2 >= 0.50
            {
                let piece2 = self.piece(t2);
                if let Some(w2) = piece2.strip_prefix(' ')
                    && valid_word(w2, 18)
                {
                    let p12 = p1 * p2;
                    if p12 >= 0.30 {
                        cands.insert(0, (format!("{w1} {w2}"), p12, t2));
                        cands.truncate(top_k);
                    }
                }
            }
        }

        Ok(cands.into_iter().map(|(w, p, _)| (w, p)).collect())
    }

    /// Decode `items` = (token, position, first sequence, last sequence, wants logits) in one
    /// pass. A token given to several sequences is computed once and shared by them.
    fn decode(&mut self, items: &[(Token, i32, i32, i32, bool)]) -> Result<(), String> {
        if items.is_empty() {
            return Ok(());
        }
        let mut token: Vec<Token> = items.iter().map(|x| x.0).collect();
        let mut pos: Vec<i32> = items.iter().map(|x| x.1).collect();
        let mut n_seq: Vec<i32> = items.iter().map(|x| x.3 - x.2 + 1).collect();
        let mut seqs: Vec<Vec<i32>> = items.iter().map(|x| (x.2..=x.3).collect()).collect();
        let mut seq_ptr: Vec<*mut i32> = seqs.iter_mut().map(|s| s.as_mut_ptr()).collect();
        let mut logits: Vec<i8> = items.iter().map(|x| x.4 as i8).collect();
        let batch = LlamaBatch {
            n_tokens: items.len() as i32,
            token: token.as_mut_ptr(),
            embd: std::ptr::null_mut(),
            pos: pos.as_mut_ptr(),
            n_seq_id: n_seq.as_mut_ptr(),
            seq_id: seq_ptr.as_mut_ptr(),
            logits: logits.as_mut_ptr(),
        };
        // SAFETY: every array has `n_tokens` entries (each sequence list as many as its count
        // says) and lives until the call returns.
        let t = std::time::Instant::now();
        let rc = unsafe { (self.api.decode)(self.ctx, &batch) };
        self.decode_s += t.elapsed().as_secs_f64();
        self.decoded_tokens += items.len() as u64;
        if rc == 0 { Ok(()) } else { Err(format!("llama_decode returned {rc}")) }
    }

    fn logits(&mut self, i: usize) -> Result<&[f32], String> {
        // SAFETY: `i` is the batch index of a token decoded with logits in the last pass; the
        // returned row has `n_vocab` floats and stays valid until the next decode.
        unsafe {
            let p = (self.api.get_logits_ith)(self.ctx, i as i32);
            if p.is_null() { Err("no logits for that token".to_string()) } else { Ok(std::slice::from_raw_parts(p, self.n_vocab)) }
        }
    }

    /// Drop from sequence 0 whatever is not a prefix of `keep`.
    fn trim_prefix(&mut self, keep: &[Token]) {
        let same = common_prefix(&self.cached, keep);
        if same < self.cached.len() {
            // SAFETY: `ctx` is live; removing a tail of sequence 0.
            let ok = unsafe { (self.api.memory_seq_rm)((self.api.get_memory)(self.ctx), 0, same as i32, -1) };
            if ok { self.cached.truncate(same) } else { self.reset() }
        }
    }

    /// Make sequence 0 hold exactly `keep`: drop what differs, decode what is new.
    fn sync_prefix(&mut self, keep: &[Token]) -> Result<(), String> {
        self.trim_prefix(keep);
        while self.cached.len() < keep.len() {
            let from = self.cached.len();
            let to = (from + self.n_batch).min(keep.len());
            let items: Vec<(Token, i32, i32, i32, bool)> = (from..to).map(|i| (keep[i], i as i32, 0, 0, false)).collect();
            if let Err(e) = self.decode(&items) {
                self.reset();
                return Err(e);
            }
            self.cached.extend_from_slice(&keep[from..to]);
        }
        Ok(())
    }

    /// One pass: the prefix tokens not yet cached (shared by sequence 0 and every variant), then
    /// each variant on its own sequence. Returns the per-token log-probabilities.
    fn score_pass(&mut self, keep: &[Token], last: Token, chunk: &[Vec<Token>], share_new_prefix: bool) -> Result<Vec<Vec<f32>>, String> {
        if share_new_prefix {
            self.trim_prefix(keep);
        } else {
            self.sync_prefix(keep)?;
        }
        let have = self.cached.len();
        let base = keep.len() as i32;
        let n = chunk.len() as i32;
        // SAFETY: `ctx` is live.
        let mem = unsafe { (self.api.get_memory)(self.ctx) };
        let mut items: Vec<(Token, i32, i32, i32, bool)> = Vec::new();
        let shared_last = self.batched && share_new_prefix;
        let mut last_idx: Option<usize> = None;
        if self.batched {
            if have > 0 {
                for k in 1..=n {
                    // SAFETY: sequence 0 holds positions 0..have; `k` is below n_seq_max.
                    unsafe { (self.api.memory_seq_cp)(mem, 0, k, 0, have as i32) };
                }
            }
            items.extend((have..keep.len()).map(|i| (keep[i], i as i32, 0, n, false)));
        }
        let new_prefix = items.len();
        let mut starts = Vec::with_capacity(chunk.len());
        if shared_last {
            // Decode `last` ONCE across sequences 0..=n, reading its 152k-vocab logits & softmax ONCE.
            let need_logits = chunk.iter().any(|v| !v.is_empty());
            last_idx = Some(items.len());
            items.push((last, base, 0, n, need_logits));
            // Each variant then follows on its own sequence from position base + 1. Its last
            // token is not decoded: nothing reads what comes after it. Token j's logits score
            // token j + 1; the first token is scored by `last`'s logits.
            for (k, v) in chunk.iter().enumerate() {
                let seq = k as i32 + 1;
                starts.push(items.len());
                for (j, &t) in v.iter().take(v.len().saturating_sub(1)).enumerate() {
                    items.push((t, base + 1 + j as i32, seq, seq, true));
                }
            }
        } else {
            // Fallback: each variant gets its own copy of `last`.
            for (k, v) in chunk.iter().enumerate() {
                let seq = if self.batched { k as i32 + 1 } else { 0 };
                starts.push(items.len());
                items.push((last, base, seq, seq, !v.is_empty()));
                for (j, &t) in v.iter().enumerate() {
                    items.push((t, base + 1 + j as i32, seq, seq, j + 1 < v.len()));
                }
            }
        }
        let decoded = if items.len() <= self.n_batch { self.decode(&items) } else { Err(format!("{} tokens in one pass, the batch holds {}", items.len(), self.n_batch)) };
        let mut rows: Vec<Vec<f32>> = Vec::with_capacity(chunk.len());
        let decoded = decoded.and_then(|()| {
            let t = std::time::Instant::now();
            if let Some(li) = last_idx {
                let (first_norm, first_logits_ptr, first_len) = {
                    let l0 = self.logits(li)?;
                    (log_softmax_norm(l0), l0.as_ptr(), l0.len())
                };
                // SAFETY: `l0` stays valid until the next `decode`; no `decode` happens inside this loop.
                let l0 = unsafe { std::slice::from_raw_parts(first_logits_ptr, first_len) };
                for (k, v) in chunk.iter().enumerate() {
                    let mut lp = Vec::with_capacity(v.len());
                    if let Some(&t0) = v.first() {
                        lp.push(l0.get(t0 as usize).map_or(f32::NEG_INFINITY, |&x| x - first_norm));
                    }
                    for (j, &tok) in v.iter().enumerate().skip(1) {
                        lp.push(log_prob(self.logits(starts[k] + j - 1)?, tok));
                    }
                    rows.push(lp);
                }
            } else {
                for (k, v) in chunk.iter().enumerate() {
                    let mut lp = Vec::with_capacity(v.len());
                    for (j, &tok) in v.iter().enumerate() {
                        lp.push(log_prob(self.logits(starts[k] + j)?, tok));
                    }
                    rows.push(lp);
                }
            }
            self.logprob_s += t.elapsed().as_secs_f64();
            if new_prefix > 0 {
                self.cached.extend_from_slice(&keep[have..]);
            }
            if shared_last {
                self.cached.push(last);
            }
            Ok(())
        });
        // take the variants out again (also after a failed read: sequence 0 keeps the prefix): sequence 0 keeps the prefix
        // SAFETY: `ctx` is live; whole-sequence and tail removals.
        unsafe {
            if self.batched {
                for k in 1..=n {
                    (self.api.memory_seq_rm)(mem, k, -1, -1);
                }
            } else {
                (self.api.memory_seq_rm)(mem, 0, base, -1);
            }
        }
        decoded.map(|()| rows)
    }
}

impl Llama {
    /// One pass beside the cache: `prefix` on sequences 1..=n (computed once, shared), each
    /// variant on its own sequence after it; sequence 0 (the cached text) is not touched.
    fn aside_pass(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        let n = variants.len() as i32;
        let base = prefix.len();
        let need_first = variants.iter().any(|v| !v.is_empty());
        let mut items: Vec<(Token, i32, i32, i32, bool)> = prefix.iter().enumerate().map(|(i, &t)| (t, i as i32, 1, n, i + 1 == base && need_first)).collect();
        let mut starts = Vec::with_capacity(variants.len());
        for (k, v) in variants.iter().enumerate() {
            let seq = k as i32 + 1;
            starts.push(items.len());
            // (a variant's last token is not decoded: nothing reads what comes after it)
            for (j, &t) in v.iter().take(v.len().saturating_sub(1)).enumerate() {
                items.push((t, (base + j) as i32, seq, seq, true));
            }
        }
        let decoded = self.decode(&items);
        let mut rows: Vec<Vec<f32>> = Vec::with_capacity(variants.len());
        let read = decoded.and_then(|()| {
            let t = std::time::Instant::now();
            for (k, v) in variants.iter().enumerate() {
                let mut lp = Vec::with_capacity(v.len());
                for (j, &tok) in v.iter().enumerate() {
                    // (token j is scored by the logits of the token before it: the prefix's last
                    // one for the first)
                    let at = if j == 0 { base - 1 } else { starts[k] + j - 1 };
                    lp.push(log_prob(self.logits(at)?, tok));
                }
                rows.push(lp);
            }
            self.logprob_s += t.elapsed().as_secs_f64();
            Ok(())
        });
        // SAFETY: `ctx` is live; whole-sequence removals of the sequences used above.
        unsafe {
            let mem = (self.api.get_memory)(self.ctx);
            for k in 1..=n {
                (self.api.memory_seq_rm)(mem, k, -1, -1);
            }
        }
        read.map(|()| rows)
    }
}

impl Lm for Llama {
    fn tokenize(&self, text: &str) -> Vec<Token> {
        self.tokenize_with(text, false)
    }

    fn start_token(&self) -> Token {
        self.start
    }

    fn has_fast_next(&self) -> bool {
        true
    }

    fn score_next(&mut self, prefix: &[Token], tokens: &[Token]) -> Result<Vec<f32>, String> {
        let Some((&last, keep)) = prefix.split_last() else { return Err("empty prefix".to_string()) };
        if prefix.len() > self.n_ctx {
            return Err(format!("{} tokens do not fit the context of {}", prefix.len(), self.n_ctx));
        }
        self.trim_prefix(keep);
        if keep.len() - self.cached.len() + 1 > self.n_batch {
            self.sync_prefix(keep)?;
        }
        let have = self.cached.len();
        let mut items: Vec<(Token, i32, i32, i32, bool)> = (have..keep.len()).map(|i| (keep[i], i as i32, 0, 0, false)).collect();
        let last_idx = items.len();
        items.push((last, keep.len() as i32, 0, 0, true));
        if let Err(e) = self.decode(&items) {
            self.reset();
            return Err(e);
        }
        self.cached.extend_from_slice(&keep[have..]);
        self.cached.push(last);
        let t = std::time::Instant::now();
        let logits = self.logits(last_idx)?;
        let norm = log_softmax_norm(logits);
        let out = tokens.iter().map(|&tok| logits.get(tok as usize).map_or(f32::NEG_INFINITY, |&x| x - norm)).collect();
        self.logprob_s += t.elapsed().as_secs_f64();
        Ok(out)
    }

    fn score_aside(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        let total = prefix.len() + variants.iter().map(|v| v.len()).sum::<usize>();
        if !self.batched || !self.share_new_prefix || prefix.is_empty() || variants.is_empty() || variants.len() > self.max_variants || total > self.n_batch || self.cached.len() + total > self.n_ctx {
            return self.score(prefix, variants);
        }
        match self.aside_pass(prefix, variants) {
            Ok(rows) => Ok(rows),
            // (the cache may be gone with the failed pass: start over, the plain way)
            Err(_) => {
                self.reset();
                self.score(prefix, variants)
            }
        }
    }

    fn score(&mut self, prefix: &[Token], variants: &[Vec<Token>]) -> Result<Vec<Vec<f32>>, String> {
        let Some((&last, keep)) = prefix.split_last() else { return Err("empty prefix".to_string()) };
        let longest = variants.iter().map(|v| v.len()).max().unwrap_or(0);
        if prefix.len() + longest > self.n_ctx {
            return Err(format!("{} + {longest} tokens do not fit the context of {}", prefix.len(), self.n_ctx));
        }
        let mut out: Vec<Vec<f32>> = Vec::with_capacity(variants.len());
        let per_pass = if self.batched { self.max_variants.max(1) } else { 1 };
        for chunk in variants.chunks(per_pass) {
            let rows = match self.score_pass(keep, last, chunk, self.batched && self.share_new_prefix) {
                Ok(rows) => rows,
                Err(_) if self.batched && self.share_new_prefix => {
                    // (this build refuses a token shared by several sequences: decode the prefix
                    // by itself from now on, at the price of one more pass)
                    self.share_new_prefix = false;
                    self.reset();
                    match self.score_pass(keep, last, chunk, false) {
                        Ok(rows) => rows,
                        Err(e) => {
                            self.reset();
                            return Err(e);
                        }
                    }
                }
                Err(e) => {
                    self.reset();
                    return Err(e);
                }
            };
            out.extend(rows);
        }
        Ok(out)
    }
}

impl Drop for Llama {
    fn drop(&mut self) {
        // SAFETY: both pointers came from the library and are freed once, context first.
        unsafe {
            (self.api.free)(self.ctx);
            (self.api.model_free)(self.model);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The loop as it was before 0.3.3 (a jump per lane and per logit), kept as the reference.
    fn branchy_norm(logits: &[f32]) -> f32 {
        let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        let cut = max - 22.0;
        let mut sum = 0.0f64;
        for block in logits.chunks(4096) {
            let mut acc = [0.0f32; 8];
            let (lanes, rest) = block.as_chunks::<8>();
            for lane in lanes {
                if lane.iter().any(|&v| v > cut) {
                    for i in 0..8 {
                        if lane[i] > cut {
                            acc[i] += exp_neg(lane[i] - max);
                        }
                    }
                }
            }
            let rest: f32 = rest.iter().filter(|&&v| v > cut).map(|v| exp_neg(v - max)).sum();
            sum += (acc.iter().sum::<f32>() + rest) as f64;
        }
        max + sum.ln() as f32
    }

    #[test]
    fn the_norm_is_fast_and_identical_to_the_branchy_one() {
        // logits shaped like a real row: most far below the top, some near it
        let mut x = 0x2545_f491_u32;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x as f32 / u32::MAX as f32) * 2.0 - 1.0
        };
        let rows: Vec<Vec<f32>> = (0..8).map(|r| (0..151_936).map(|i| rnd() * 6.0 - 4.0 + if i % 997 == r { 20.0 } else { 0.0 }).collect()).collect();
        for row in &rows {
            assert_eq!(log_softmax_norm(row).to_bits(), branchy_norm(row).to_bits());
        }
        let time = |f: &dyn Fn(&[f32]) -> f32| {
            let t = std::time::Instant::now();
            let mut z = 0.0;
            for _ in 0..25 {
                for row in &rows {
                    z += f(row);
                }
            }
            (t.elapsed().as_secs_f64() * 1000.0 / 200.0, z)
        };
        let (old, _) = time(&branchy_norm);
        let (new, _) = time(&log_softmax_norm);
        eprintln!("log-softmax norm per row: {old:.3} ms before, {new:.3} ms now");
    }

    #[test]
    fn log_prob_is_the_log_softmax() {
        let logits = [1.0f32, 2.0, 3.0, -50.0];
        let z: f32 = logits.iter().map(|v| v.exp()).sum::<f32>().ln();
        for (i, v) in logits.iter().enumerate().take(3) {
            assert!((log_prob(&logits, i as Token) - (v - z)).abs() < 1e-5);
        }
        assert!((log_prob(&logits, 3) - (-50.0 - z)).abs() < 1e-3);
        assert_eq!(log_prob(&logits, 9), f32::NEG_INFINITY);
    }

    #[test]
    fn the_fast_exponential_is_close() {
        let mut x = 0.0f32;
        while x > -60.0 {
            let (got, want) = (exp_neg(x) as f64, (x as f64).exp());
            assert!((got - want).abs() <= want * 1e-5, "{x}: {got} vs {want}");
            x -= 0.137;
        }
        assert!(exp_neg(-500.0) < 1e-30);
        assert_eq!(exp_neg(0.0), 1.0);
    }

    #[test]
    fn log_prob_over_a_large_vocabulary() {
        // a pseudo-random row of 20,003 logits against the plain f64 sum
        let mut state = 12345u32;
        let logits: Vec<f32> = (0..20_003)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 8) as f32 / (1u32 << 24) as f32 * 40.0 - 25.0
            })
            .collect();
        let z = logits.iter().map(|v| (*v as f64).exp()).sum::<f64>().ln();
        for t in [0usize, 77, 20_002] {
            assert!((log_prob(&logits, t as Token) as f64 - (logits[t] as f64 - z)).abs() < 1e-3);
        }
    }

    #[test]
    fn common_prefix_counts_equal_heads() {
        assert_eq!(common_prefix(&[1, 2, 3], &[1, 2, 4, 5]), 2);
        assert_eq!(common_prefix(&[], &[1]), 0);
        assert_eq!(common_prefix(&[7, 8], &[7, 8]), 2);
    }
}
