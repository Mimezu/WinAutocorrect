//! M0 spike: does `llama-cpp-2` build on this PC, and how long do a 300-token
//! prefill + 6 greedy tokens take through the Rust bindings?
//! Usage: llm-rs <model.gguf> [threads]

use std::num::NonZeroU32;
use std::time::Instant;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::sampling::LlamaSampler;

const PROMPT_SEED: &str = "Salut, je voulais juste te dire que la réunion de demain est reportée à jeudi. \
On se retrouve au même endroit, vers dix heures, et on en profitera pour parler du projet. \
Hey, quick note about tomorrow: the meeting moved to Thursday, same place, around ten. \
Bring the notes from last week if you still have them, and we will go over the plan together. ";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let model_path = args.next().expect("usage: llm-rs <model.gguf> [threads]");
    let threads: i32 = args.next().map(|s| s.parse().unwrap()).unwrap_or(8);

    let backend = LlamaBackend::init()?;
    let model_params = LlamaModelParams::default();
    let t0 = Instant::now();
    let model = LlamaModel::load_from_file(&backend, &model_path, &model_params)?;
    println!("model load: {:.0} ms", t0.elapsed().as_secs_f64() * 1e3);

    let ctx_params = LlamaContextParams::default()
        .with_n_ctx(Some(NonZeroU32::new(1024).unwrap()))
        .with_n_threads(threads)
        .with_n_threads_batch(threads);
    let mut ctx = model.new_context(&backend, ctx_params)?;

    // Build a prompt of ~300 tokens by repeating the seed text.
    let mut prompt = String::new();
    let mut tokens = Vec::new();
    while tokens.len() < 300 {
        prompt.push_str(PROMPT_SEED);
        tokens = model.vocab().tokenize(prompt.as_bytes(), true, true);
    }
    tokens.truncate(300);
    println!("prompt tokens: {}", tokens.len());

    let mut batch = LlamaBatch::new(512, 1);
    let last = tokens.len() - 1;
    for (i, &tok) in tokens.iter().enumerate() {
        batch.add(tok, i as i32, &[0], i == last)?;
    }

    // Warm-up decode of the whole prompt (first pass includes thread pool spin-up etc.).
    for round in 0..3 {
        ctx.clear_kv_cache();
        let t = Instant::now();
        ctx.decode(&mut batch)?;
        println!("round {round}: prefill 300 tokens: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);

        let mut sampler = LlamaSampler::greedy();
        let mut n_cur = batch.n_tokens();
        let mut out = String::new();
        let mut gen_batch = LlamaBatch::new(8, 1);
        let t = Instant::now();
        let mut per_token = Vec::new();
        for _ in 0..6 {
            let tt = Instant::now();
            let token = sampler.sample(&ctx, -1);
            sampler.accept(token);
            out.push_str(&model.vocab().token_to_piece(token, true, None).iter().map(|&b| b as char).collect::<String>());
            gen_batch.clear();
            gen_batch.add(token, n_cur, &[0], true)?;
            n_cur += 1;
            ctx.decode(&mut gen_batch)?;
            per_token.push(tt.elapsed().as_secs_f64() * 1e3);
        }
        println!(
            "round {round}: 6 greedy tokens: {:.1} ms total, per token {:?} ms -> {:?}",
            t.elapsed().as_secs_f64() * 1e3,
            per_token.iter().map(|v| (v * 10.0).round() / 10.0).collect::<Vec<_>>(),
            out
        );
    }
    Ok(())
}
