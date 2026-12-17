//! Every tunable number of the engine, in one place, with the value it ships with. The values
//! were set on 2026-12-04 by random search plus coordinate descent over the M1 test sets
//! (docs/research/M1-engine.md §4); the comments say what each knob does, not why its value.
//! The decision rule is `gain(best) > tau_base + k_protect * protect`; everything else here
//! feeds `gain` (edit costs, language-model weight) or `protect` (the weights of 02 §4.2).
//! Costs are natural-log units: a cost of 1.0 means "e times less likely".
//! Pure parts (tested): JSON round trip, `set` by name. Doc: docs/ENGINE.md §5.

use serde::{Deserialize, Serialize};

/// All parameters. `Params::default()` is the tuned set; `eval --param name=value` overrides one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Params {
    // --- decision ---
    /// Minimum gain (log-odds of the best candidate over "leave it") to correct at protect = 0.
    pub tau_base: f32,
    /// How fast the threshold rises with the protection score: tau = tau_base + k_protect * protect.
    pub k_protect: f32,
    /// No distance-2 correction at or above this protection score (02 §4.2).
    pub protect_no_d2: f32,
    /// No correction at all at or above this protection score (02 §4.2).
    pub protect_no_fix: f32,
    /// Best candidate must beat the runner-up by this many log units (ln 3 = "within a factor of 3" is doubt).
    pub margin_runner_up: f32,
    /// Distance-2 candidates must beat the runner-up by this much more (02 §2.3: 10x).
    pub margin_runner_up_d2: f32,
    /// The runner-up margin of a one-slip candidate once the next word is read (read-ahead).
    pub margin_runner_up_read: f32,
    /// With the next word read, two close one-slip candidates are told apart by the raw pair
    /// counts on both sides when one leads by this much (ln); 0 turns it off.
    pub tie_pair_margin: f32,
    /// Shortest typed word (letters) that may receive a distance-2 correction.
    pub min_len_d2: usize,
    /// Shortest typed word (letters) corrected at distance 1 without a bigram check.
    pub min_len_d1_free: usize,
    /// A short word's target this frequent (per million) needs no attested bigram when the
    /// previous word is too rare for the pair to be expected in the corpus (`Kueck qas` -> was).
    pub short_free_fpm: f32,
    /// The expected corpus count of (previous word, target) under which a missing bigram is no
    /// evidence against the target.
    pub short_expected_min: f32,
    /// ...and only for a cheap slip (a swap, a neighbouring key): not `one` -> `done`.
    pub short_free_max_cost: f32,
    /// Lowest frequency (per million) of a distance-1 target.
    pub min_fpm_d1: f32,
    /// Lowest frequency (per million) of a distance-2 target.
    pub min_fpm_d2: f32,
    /// Typed words this long (letters) get candidates three slips away (0 = never), and their
    /// distance-2 and -3 targets need only `min_fpm_long`.
    pub min_len_d3: usize,
    /// The frequency floor of distance-2 and -3 targets for words of `min_len_d3`+ letters.
    pub min_fpm_long: f32,
    /// Added to the gain of a distance-2 or -3 candidate per letter from `min_len_d3` on.
    pub bonus_long_letter: f32,
    /// Lowest frequency (per million) of a split-word half.
    pub min_fpm_split: f32,
    /// Shortest unknown token that may be split into two words.
    pub min_len_split: usize,

    // --- language model ---
    /// Weight of the language-model term against the edit cost.
    pub lambda_lm: f32,
    /// log P of an unknown word: the baseline the best candidate must beat.
    pub log_p_unknown: f32,
    /// log P of a word the bigram corpus never saw after w1 (stupid back-off weight, ln 0.4).
    pub log_backoff: f32,
    /// log P of a lexicon word missing from a language: ln(1e-9).
    pub log_p_oov_lang: f32,
    /// A candidate only in a language whose mixture weight is below this is dropped (02 §5.2).
    pub min_lang_weight: f32,
    /// Forgetting per token of the running language estimate (02 §5.1: 0.5).
    pub lang_alpha: f32,
    /// Prior P(fr) for a US layout.
    pub lang_prior_us: f32,
    /// Prior P(fr) for an AZERTY layout.
    pub lang_prior_azerty: f32,
    /// Accent restoration of 1–2 letter words (ca -> ça) needs P(fr) above this.
    pub accent_short_min_p_fr: f32,
    /// Accent candidates are scored with at least this P(fr): a word minus its accents is French.
    pub accent_as_french_p_fr: f32,
    /// Below this P(fr) the accent candidates compete with the others instead of replacing them.
    pub accent_exclusive_min_p_fr: f32,
    /// The French sibling of a cross-language accent fix must have at least this frequency.
    pub accent_cross_min_sibling_fpm: f32,
    /// A typed word this frequent in English needs the French bigram attested before it is swapped.
    pub accent_cross_bigram_above_fpm: f32,
    /// Exponent sharpening the language mixture weights (1 = linear in P(fr)).
    pub lang_sharpness: f32,
    /// Cross-language accent repair: a word valid only in English (ca, tres, meme) becomes its
    /// French accent sibling (ça, très, même) in a strongly French context.
    pub accent_cross: bool,
    /// ... when the running P(fr) is at least this.
    pub accent_cross_min_p_fr: f32,
    /// ... and the sibling beats the typed word by this many log units in the mixed LM (ln 50).
    pub accent_cross_min_odds: f32,
    /// ... and, if the typed form is also French, the sibling is this many times more frequent in French.
    pub accent_cross_sibling_ratio: f32,
    /// Below `accent_cross_min_p_fr`, the French reading of the word with its neighbours must beat
    /// the English one by this many log units (`comme ca`, `ca va`).
    pub accent_cross_reading: f32,
    /// `ca` is `ça` from this P(fr) whatever follows; below `cedilla_english_p_fr` the text is
    /// English; between them unless the next word is English.
    pub cedilla_min_p_fr: f32,
    pub cedilla_english_p_fr: f32,

    // --- edit costs (keyboard model) ---
    pub cost_sub_adjacent: f32,
    pub cost_sub_diagonal: f32,
    pub cost_sub_same_row: f32,
    pub cost_sub_far: f32,
    pub cost_sub_shift_pair: f32,
    pub cost_sub_accent: f32,
    pub cost_transpose: f32,
    pub cost_delete: f32,
    /// Cost of an apostrophe left out (`varietys` for variety's, `dont`).
    pub cost_delete_apostrophe: f32,
    /// Weight of the word after a candidate, when it is known (read-ahead): its pointwise
    /// association with the candidate is added to the language-model score.
    pub w_right: f32,
    // --- real-word slips (realword.rs), decided once the next word is known ---
    pub rw_on: bool,
    /// Only below this P(fr).
    pub rw_max_p_fr: f32,
    /// The odds against a slip at all (ln units), added to every slip's own cost.
    pub rw_base: f32,
    pub rw_cost_swap: f32,
    pub rw_cost_key: f32,
    pub rw_cost_drop: f32,
    pub rw_cost_extra: f32,
    pub rw_cost_confusion: f32,
    /// Added when the slip touches the first letter (`wits` / its), and when the two words are
    /// forms of one word (`innocents` / innocent: grammar, not a slip).
    pub rw_cost_first: f32,
    pub rw_cost_form: f32,
    /// Added again for a letter typed in front of the word (`sand` for and).
    pub rw_cost_front: f32,
    /// Added for a typed word of `rw_long_from` letters or more: a long word typed is rarely a
    /// slip into another word (`rainy` / rain, `groan` / grown, `faxed` / faced).
    pub rw_long_from: u32,
    pub rw_cost_long: f32,
    /// Only with a known word before (or a sentence start): with an unknown one, the evidence
    /// is one-sided and the more frequent word always wins (`Wildernest inn` / in).
    pub rw_need_prev: bool,
    /// The typed word is never in doubt when it pairs at least this often with both neighbours.
    pub rw_typed_pair_max: f32,
    /// Nor when it pairs this often with either neighbour (slips by sound excepted).
    pub rw_typed_side_max: f32,
    /// The neighbour: at least this frequent (per million), and this many times the typed word.
    pub rw_min_fpm: f32,
    pub rw_min_ratio: f32,
    /// The neighbour's pairs with the next word (and the previous word, when known): at least
    /// this many in the corpus.
    pub rw_min_pair: f32,
    /// Its log-likelihood ratio over the typed word, and its lead over the next neighbour.
    pub rw_margin: f32,
    pub rw_lead: f32,

    // --- two words together: a space one letter off, a / à (pair.rs) ---
    pub pairs: bool,
    /// Weights of `pair::features`, for no, one and two typed words the dictionary does not know,
    /// and the ln odds each needs.
    pub ps_weights: [[f32; crate::pair::FEATURES.len()]; 3],
    pub ps_min: [f32; 3],
    /// What one typo costs in ln P, plus this much per unit of keyboard cost; a missing accent.
    pub ps_typo: f32,
    pub ps_typo_key: f32,
    pub ps_accent: f32,
    /// ... and one letter typed for the two that meet at the space (`abou this`).
    pub ps_shared: f32,
    /// Odds lost by a reading that needs an accent put back too (`un eecole`).
    pub ps_accents: f32,
    /// Odds to spare before a rare name that opens a sentence is taken apart (`Ila ttend`).
    pub ps_named: f32,
    /// a -> à: evidence needed from the word after alone, and from the word before.
    pub ag_right: f32,
    pub ag_left: f32,
    /// Weights of `pair::grave_features` (ln odds of `à`), and what it takes to write `à` for `a`,
    /// and `a` for `à`.
    pub ag_weights: [f32; crate::pair::GRAVE_FEATURES.len()],
    pub ag_to_grave: f32,
    pub ag_to_verb: f32,
    /// ... unless `la`, `au`, `sa` fits that much better there (ln).
    pub ag_rival: f32,
    pub cost_insert: f32,
    pub cost_insert_adjacent: f32,
    pub cost_insert_double: f32,
    /// Added when an edit touches the first letter (people rarely mistype it; names differ there).
    pub cost_first_letter: f32,
    /// Added when an edit touches the last letter (cheaper than the first: hitting space early).
    pub cost_last_letter: f32,
    /// Cost of a missing space (split-word candidate).
    pub cost_split: f32,
    /// Added to every distance-2 candidate (two independent slips are rarer than two costs suggest).
    pub cost_d2_penalty: f32,
    /// Bonus (subtracted) per learned accept of this exact typed -> intended pair, capped.
    pub bonus_personal_pair: f32,
    pub bonus_personal_pair_cap: f32,

    // --- protection weights, log-odds (02 §4.2) ---
    pub w_bias: f32,
    pub w_cap_mid: f32,
    pub w_cap_start: f32,
    pub w_cap_start_long: f32,
    /// Letters from which a capitalised sentence-start word counts as long.
    pub cap_long_len: usize,
    pub w_confident: f32,
    pub w_hesitant: f32,
    pub w_seen_session: f32,
    pub w_seen_session_cap: f32,
    pub w_window: f32,
    pub w_app_lexicon: f32,
    pub w_nearest_d2: f32,
    pub w_rare_target: f32,
    pub w_first_letter: f32,
    pub w_far_key: f32,
    pub w_ambiguous: f32,
    pub w_long_pronounceable: f32,
    pub w_possessive: f32,
    pub w_lid_neither: f32,
    pub w_lid_strong: f32,
    pub w_after_determiner: f32,
    pub w_place_prep: f32,
    /// Frequency (per million) below which a target counts as rare.
    pub rare_target_fpm: f32,
    /// Char-trigram mean log-prob below which a token "looks like neither language".
    pub lid_neither_below: f32,
    /// Char-trigram mean log-prob above which a token "looks strongly like EN/FR".
    pub lid_strong_above: f32,

    // --- capitals ---
    /// Capitalise an unknown lowercase word at a sentence start.
    pub caps_unknown_at_sentence_start: bool,
    /// Recase a lowercase word whose only dictionary spelling is capitalised (paris -> Paris) mid-sentence.
    pub recase_dictionary_proper: bool,
    /// Lowest frequency (per million) of a dictionary proper noun recased mid-sentence.
    pub recase_min_fpm: f32,
    /// English "i" rule needs P(fr) below this.
    pub english_i_max_p_fr: f32,
    /// Chat continuation heuristic: no capital after a newline when the word is a lowercase conjunction.
    pub caps_chat_continuation: bool,

    // --- learning ---
    /// Reverts of the same pair before it is learned permanently.
    pub reverts_to_learn: u32,
    /// Learn from typing alone: an unknown word typed confidently becomes a word of the user's
    /// (`confident_*`), of an app (`app_sightings`), or of the session (`session_seen_gate`).
    /// Off since 2026-12-06: fast typing is no proof (the user's own `tyo`, typed fast four
    /// times while talking about it, was learned as a word). Only an undone correction teaches
    /// a word now; with this off, `Engine::on_session_start` drops what typing alone taught.
    pub learn_from_typing: bool,
    // --- suggestions (predict.rs) ---
    /// Shortest typed prefix (letters) that gets completions.
    pub suggest_min_prefix: usize,
    /// A completion adds at least this many letters.
    pub suggest_min_added: usize,
    /// The best completion shows only at or above this probability.
    pub suggest_min_p: f32,
    /// The best next word shows only at or above this probability.
    pub suggest_next_min_p: f32,
    /// Other suggestions show at or above this probability.
    pub suggest_alt_min_p: f32,
    /// Confident sightings before an unknown word is learned.
    pub confident_to_learn: u32,
    /// ... across at least this many sessions.
    pub confident_sessions: u32,
    /// Or this many confident sightings in one session.
    pub confident_one_session: u32,
    /// Confident sightings in one app before the word joins that app's lexicon.
    pub app_sightings: u32,
    /// Half-life in days of accept and self-correction counts.
    pub half_life_days: f32,
    /// A token typed confidently this many times in the session is never corrected.
    pub session_seen_gate: u32,
    /// An unknown word already in the text before the caret (typed and kept) is left as typed.
    pub seen_in_text_gate: bool,
}

/// How bold the corrections are: the user's one dial over the decision thresholds. Careful is
/// the tuned set (`Params::default()`); the others lower the bar and accept more doubt. Measured
/// on the M1 sets in docs/research/M2-strength.md: the cost shows on names typed for the first
/// time, not on clean text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Strength {
    Careful,
    #[default]
    Balanced,
    Bold,
}

impl Strength {
    pub const ALL: [Strength; 3] = [Strength::Careful, Strength::Balanced, Strength::Bold];
}

impl Params {
    /// These parameters with the decision thresholds of `level` (absolute values: applying a
    /// level twice, or after another, gives the same result).
    pub fn with_strength(mut self, level: Strength) -> Params {
        let base = Params::default();
        let (margin, tau, k, margin_d2, no_d2) = match level {
            Strength::Careful => (base.margin_runner_up, base.tau_base, base.k_protect, base.margin_runner_up_d2, base.protect_no_d2),
            Strength::Balanced => (1.5, -0.5, base.k_protect, base.margin_runner_up_d2, base.protect_no_d2),
            Strength::Bold => (1.0, -1.0, 3.0, 1.2, 0.75),
        };
        self.margin_runner_up = margin;
        self.tau_base = tau;
        self.k_protect = k;
        self.margin_runner_up_d2 = margin_d2;
        self.protect_no_d2 = no_d2;
        self
    }
}

impl Default for Params {
    fn default() -> Self {
        Params {
            tau_base: 0.0,
            k_protect: 4.0,
            protect_no_d2: 0.65,
            protect_no_fix: 0.85,
            margin_runner_up: 2.0,
            margin_runner_up_d2: 1.6,
            margin_runner_up_read: 1.5,
            tie_pair_margin: 2.0,
            min_len_d2: 4,
            min_len_d1_free: 4,
            short_free_fpm: 300.0,
            short_expected_min: 3.0,
            short_free_max_cost: 2.0,
            min_fpm_d1: 0.3,
            min_fpm_d2: 2.0,
            min_len_d3: 6,
            min_fpm_long: 0.3,
            bonus_long_letter: 0.6,
            min_fpm_split: 5.0,
            min_len_split: 6,

            lambda_lm: 0.7,
            log_p_unknown: -19.0,
            log_backoff: -0.92,
            log_p_oov_lang: -20.7,
            min_lang_weight: 0.1,
            lang_alpha: 0.5,
            lang_prior_us: 0.3,
            lang_prior_azerty: 0.7,
            accent_short_min_p_fr: 0.5,
            accent_as_french_p_fr: 0.6,
            accent_exclusive_min_p_fr: 0.2,
            accent_cross_min_sibling_fpm: 10.0,
            accent_cross_bigram_above_fpm: 100.0,
            lang_sharpness: 2.0,
            accent_cross: true,
            accent_cross_min_p_fr: 0.8,
            accent_cross_min_odds: 3.9,
            accent_cross_sibling_ratio: 5.0,
            accent_cross_reading: 4.0,
            cedilla_min_p_fr: 0.5,
            cedilla_english_p_fr: 0.25,

            cost_sub_adjacent: 1.0,
            cost_sub_diagonal: 1.4,
            cost_sub_same_row: 2.2,
            cost_sub_far: 3.0,
            cost_sub_shift_pair: 0.8,
            cost_sub_accent: 0.4,
            cost_transpose: 0.75,
            cost_delete: 1.2,
            cost_delete_apostrophe: 0.3,
            w_right: 1.5,
            rw_on: true,
            rw_max_p_fr: 0.3,
            rw_base: 4.0,
            rw_cost_swap: 0.0,
            rw_cost_key: 0.5,
            rw_cost_drop: 0.3,
            rw_cost_extra: 0.5,
            rw_cost_confusion: 0.5,
            rw_cost_first: 3.0,
            rw_cost_form: 100.0,
            rw_cost_front: 2.0,
            rw_long_from: 5,
            rw_cost_long: 1.0,
            rw_need_prev: false,
            rw_typed_pair_max: 5.0,
            rw_typed_side_max: 1e9,
            rw_min_fpm: 20.0,
            rw_min_ratio: 2.0,
            rw_min_pair: 3.0,
            rw_margin: 4.0,
            rw_lead: 1.0,

            pairs: true,
            ps_weights: [
                [-3.45, 0.55, 0.23, 0.04, 0.15, -0.30, -0.85, 2.16, 0.07, 0.00, 0.58, -0.93, 4.25, 7.79, 0.95, -0.22, -0.66, -1.05, -0.60, -0.50, 0.16, -0.21],
                [2.50, 0.06, 0.48, 0.29, 0.09, 0.49, -0.40, 0.32, -0.06, -0.32, -0.17, 1.53, 1.85, -1.30, -1.00, -0.53, 0.88, -0.30, -1.10, -1.65, 0.05, 0.03],
                [-6.98, 0.01, 0.99, 0.19, 1.07, -0.58, -0.27, 1.28, -0.08, -0.40, -0.62, 0.65, 7.66, 5.03, 2.04, 4.90, 1.99, -0.11, -1.59, 0.18, 0.19, -0.15],
            ],
            ps_min: [3.7, 4.2, 3.0],
            ps_typo: 4.0,
            ps_typo_key: 2.0,
            ps_accent: 0.5,
            ps_shared: 3.5,
            ps_accents: 2.0,
            ps_named: 1.0,
            ag_right: 4.2,
            ag_left: 3.4,
            ag_weights: [1.08, 0.51, 0.72, 1.60, -0.82, 0.83, -0.01, 1.41, -0.18, -1.66, -1.19, 1.22, -5.76, 1.09, -2.08, -0.20, -1.50, 3.74, -1.03, 0.19, -1.89, -0.27, 1.18, 3.15, -0.30, -1.13, -0.32, -0.70, -0.44, -0.44, 0.14, -0.28],
            ag_to_grave: 6.0,
            ag_to_verb: 5.0,
            ag_rival: 1.5,
            cost_insert: 2.2,
            cost_insert_adjacent: 1.2,
            cost_insert_double: 1.0,
            cost_first_letter: 1.0,
            cost_last_letter: 0.3,
            cost_split: 1.5,
            cost_d2_penalty: 1.0,
            bonus_personal_pair: 0.7,
            bonus_personal_pair_cap: 2.0,

            w_bias: -2.6,
            w_cap_mid: 3.5,
            w_cap_start: 1.2,
            w_cap_start_long: 3.0,
            cap_long_len: 6,
            w_confident: 0.4,
            w_hesitant: -0.8,
            w_seen_session: 1.5,
            w_seen_session_cap: 3.0,
            w_window: 3.0,
            w_app_lexicon: 2.0,
            w_nearest_d2: 1.0,
            w_rare_target: 0.5,
            w_first_letter: 0.5,
            w_far_key: 0.8,
            w_ambiguous: 1.5,
            w_long_pronounceable: 0.5,
            w_possessive: 0.3,
            w_lid_neither: 0.8,
            w_lid_strong: -0.5,
            w_after_determiner: -0.5,
            w_place_prep: 0.8,
            rare_target_fpm: 5.0,
            lid_neither_below: -4.2,
            lid_strong_above: -2.6,

            caps_unknown_at_sentence_start: true,
            recase_dictionary_proper: true,
            recase_min_fpm: 2.0,
            english_i_max_p_fr: 0.5,
            caps_chat_continuation: true,

            reverts_to_learn: 2,
            learn_from_typing: false,
            suggest_min_prefix: 2,
            suggest_min_added: 2,
            suggest_min_p: 0.30,
            suggest_next_min_p: 0.30,
            suggest_alt_min_p: 0.06,
            confident_to_learn: 3,
            confident_sessions: 2,
            confident_one_session: 5,
            app_sightings: 2,
            half_life_days: 60.0,
            session_seen_gate: 2,
            seen_in_text_gate: true,
        }
    }
}

impl Params {
    /// Set one parameter by its field name from a string ("tau_base=1.5"). Returns false if unknown.
    pub fn set(&mut self, name: &str, value: &str) -> bool {
        // (serde does the field matching: one JSON object with the single key is merged in)
        let Ok(mut json) = serde_json::to_value(&*self) else { return false };
        let Some(map) = json.as_object_mut() else { return false };
        let Some(slot) = map.get_mut(name) else { return false };
        let parsed = match slot {
            serde_json::Value::Bool(_) => value.parse::<bool>().ok().map(serde_json::Value::from),
            serde_json::Value::Number(n) if n.is_u64() => value.parse::<u64>().ok().map(serde_json::Value::from),
            _ => value.parse::<f64>().ok().map(serde_json::Value::from),
        };
        let Some(v) = parsed else { return false };
        *slot = v;
        match serde_json::from_value::<Params>(json) {
            Ok(p) => {
                *self = p;
                true
            }
            Err(_) => false,
        }
    }

    /// Read one parameter as f64 by its field name (bools as 0/1).
    pub fn get(&self, name: &str) -> Option<f64> {
        let json = serde_json::to_value(self).ok()?;
        match json.get(name)? {
            serde_json::Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            serde_json::Value::Number(n) => n.as_f64(),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameters_survive_a_json_round_trip() {
        let p = Params::default();
        let s = serde_json::to_string(&p).unwrap();
        let back: Params = serde_json::from_str(&s).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn a_parameter_can_be_set_by_name() {
        let mut p = Params::default();
        assert!(p.set("tau_base", "2.5"));
        assert_eq!(p.tau_base, 2.5);
        assert!(p.set("min_len_d2", "6"));
        assert_eq!(p.min_len_d2, 6);
        assert!(p.set("recase_dictionary_proper", "false"));
        assert!(!p.recase_dictionary_proper);
        assert!(!p.set("no_such_thing", "1"));
        assert!(!p.set("tau_base", "abc"));
        assert_eq!(p.get("tau_base"), Some(2.5));
    }
}
