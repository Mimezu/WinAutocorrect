//! WinAutocorrect's sentence model, the "second look": the engine decides each word alone when
//! Space is pressed, with one word of context; this crate re-reads a word a moment later, with
//! the words typed after it, and lets a local language model (Qwen3-0.6B through llama.cpp)
//! choose between the word as typed and a short list of alternatives. It repairs what the
//! engine cannot see: that / than / the for `tha`, `tyo`, their / there, its / it's, a dropped
//! apostrophe, `it start to work`, French a / à and -er / -é.
//!
//! Shape: `candidates` asks the engine for spelling candidates and `confusion` (one table) for
//! real-word alternatives; `llm` scores every variant of the sentence in one pass over a cached
//! prefix; `review` decides, and prefers leaving the text alone. `inject` builds the test set
//! of the bench (`sent-eval`).
//!
//! ```no_run
//! # use sentence::{Config, Env, LlamaConfig, Llama, Reviewer};
//! # fn demo(engine: &engine::Engine) -> Result<(), String> {
//! let lm = Llama::load(&LlamaConfig::new("llama-dlls", "Qwen3-0.6B-Q8_0.gguf"))?;
//! let mut reviewer = Reviewer::new(lm, Config::default());
//! // after each word boundary, with the text before the caret:
//! for fix in reviewer.review(engine, "it doesn't feel tha good.", &Env::default(), false) {
//!     println!("word {}: {} -> {} (+{:.1})", fix.word_index, fix.from, fix.to, fix.margin);
//! }
//! # Ok(()) }
//! ```
//! Doc: docs/research/M3-sentence.md.

pub mod candidates;
pub mod confusion;
pub mod family;
pub mod inject;
pub mod llm;
pub mod numcue;
pub mod review;
pub mod words;

pub use candidates::{Candidate, CandidateParams, Env, Proposal, Skip};
pub use confusion::{Confusions, Kind, Lang};
pub use family::Families;
pub use llm::{Llama, LlamaConfig, Lm, Token};
pub use review::{Config, Fix, Look, Reviewer};
