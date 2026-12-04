"""Set 4: mixed EN/FR sentences (public, data/eval/mixed.tsv + data/eval/clean_mixed.txt).

Sentences come from BridgeControl with a generic prompt (cached in generated/mixed_sentences.json).
Each accepted sentence yields one typo row (keyboard model, 1-2 edits, non-word, gold is a real
word) and one clean row (expected == typed) at the same position.
"""
from __future__ import annotations

import random

import llm
from evalcommon import WORD_RE, Row, boundary_after, context_before, log, tokens_with_spans
from keyboard import make_typo

PROMPT = (
    "Write 25 casual chat-style sentences by a bilingual speaker who switches between French and English "
    "in the middle of the sentence (natural code-switching, as in a Montreal or Paris group chat). "
    "Rules: each sentence has 10 to 20 words; at least 4 words are clearly English and at least 4 clearly French; "
    "vary where the switch happens (start in French half the time, in English the other half; sometimes switch twice); "
    "perfect spelling and accents; no proper names of real people, companies or places; no numbers, URLs, hashtags, "
    "emojis or quotation marks; vary the topics widely (gaming, cooking, work, weather, weekend plans, family, "
    "commuting, pets, music, studying, shopping, sport, health). "
    "Output only a JSON array of 25 strings."
)
CALLS = 24
TARGET = 500


def accept(s: str, lex) -> bool:
    words = WORD_RE.findall(s)
    if not 8 <= len(words) <= 24 or any(ch.isdigit() for ch in s) or '"' in s:
        return False
    en = sum(1 for w in words if lex.only_in(w, "en"))
    fr = sum(1 for w in words if lex.only_in(w, "fr"))
    if en < 3 or fr < 3:
        return False
    # every word must be a known EN or FR word (LLM output is data; we check it)
    return all(lex.is_word(w) for w in words)


def build(lex, rng: random.Random, refresh: bool = False, offline: bool = False) -> tuple[list[Row], list[str]]:
    try:
        raw = llm.cached_list("mixed_sentences", PROMPT, 0 if offline else CALLS, refresh=refresh)
    except RuntimeError as e:
        log(f"[mixed] {e}; using whatever is cached")
        raw = llm.cached_list("mixed_sentences", PROMPT, 0)
    sents = [s for s in raw if accept(s, lex)]
    log(f"[mixed] {len(raw)} generated, {len(sents)} accepted")
    rng.shuffle(sents)
    rows: list[Row] = []
    clean: list[str] = []
    for s in sents:
        if len(clean) >= TARGET:
            break
        toks = [(w, a, b) for w, a, b in tokens_with_spans(s) if w.isalpha() and len(w) >= 4]
        if not toks:
            continue
        rng.shuffle(toks)
        layout = rng.choice(["us-intl", "us-intl", "azerty"])
        made = None
        for w, a, b in toks:
            t = make_typo(w, rng, layout, lex.is_word)
            if t:
                made = (w, a, b, t)
                break
        if not made:
            continue
        w, a, b, t = made
        ctx, bd = context_before(s, a), boundary_after(s, b)
        rows.append(Row("", ctx, t, w, "mix", "typo", boundary=bd, layout=layout, src="llm-mixed"))
        rows.append(Row("", ctx, w, w, "mix", "clean", boundary=bd, src="llm-mixed"))
        clean.append(s)
    log(f"[mixed] {len(rows)} rows, {len(clean)} clean sentences")
    return rows, clean
