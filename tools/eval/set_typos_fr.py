"""Set 2: French typing errors and accent errors.

public  data/eval/typos_fr.tsv          accent-stripped words in Tatoeba sentences (kind=accent),
                                        AZERTY and QWERTY keyboard typos on Tatoeba sentences
private data/eval-private/typos_fr.tsv  WiCoPaCo non-word errors (license unstated), GitHub Typo
                                        Corpus FR edits, accent + keyboard typos on Leipzig FR
"""
from __future__ import annotations

import random

import sources
from evalcommon import Row, boundary_after, context_before, has_accent, log, strip_accents, tokens_with_spans
from set_typos_en import synthetic_rows

TARGETS = {"accent_public": 700, "accent_realword": 60, "synthetic_public": 450, "wicopaco": 800,
           "github": 300, "accent_private": 250, "synthetic_private": 250}

# Real-word accent pairs from 02 §5.3 (b); the stripped form is itself a word.
REALWORD_PAIRS = {"à": "a", "où": "ou", "là": "la", "dû": "du", "sûr": "sur", "dès": "des", "mûr": "mur"}


def accent_rows(sents: list[str], n: int, n_realword: int, rng: random.Random, lex, src: str,
                per_gold: int = 3) -> list[Row]:
    """One accent-stripped word per sentence; at most `per_gold` rows per gold word (été, être …)."""
    from collections import Counter
    rows, nreal, used = [], 0, Counter()
    for s in sents:
        if len(rows) >= n + nreal and nreal >= n_realword:
            break
        toks = [(w, a, b) for w, a, b in tokens_with_spans(s) if w.isalpha() and has_accent(w)]
        if not toks:
            continue
        rng.shuffle(toks)
        for w, a, b in toks:
            sk = strip_accents(w)
            if sk == w or not lex.is_word(w, "fr") or used[w.lower()] >= per_gold:
                continue
            used[w.lower()] += 1
            if w.lower() in REALWORD_PAIRS:  # a/à, ou/où …: both forms are words (02 §5.3 b)
                if nreal < n_realword:
                    nreal += 1
                    rows.append(Row("", context_before(s, a), sk, w, "fr", "realword", boundary=boundary_after(s, b), src=src))
                    break
                continue
            if lex.is_dict_word(sk, "fr"):  # stripped form is itself French (côte/cote): ambiguous, skip
                continue  # (being an English word, like ca/meme/tres/etre's "etre", does not exclude it)
            if len(rows) - nreal >= n:
                break
            rows.append(Row("", context_before(s, a), sk, w, "fr", "accent", boundary=boundary_after(s, b), src=src))
            break
    return rows


def build(lex, sents, rng: random.Random) -> tuple[list[Row], list[Row]]:
    pub: list[Row] = []
    priv: list[Row] = []

    tat = sents.sample("tatoeba", "fr", 6000, rng)
    acc = accent_rows(tat[:3500], TARGETS["accent_public"], TARGETS["accent_realword"], rng, lex, "accent-tatoeba")
    pub += acc
    log(f"[typos_fr] accent (tatoeba): {len(acc)} rows")
    syn = synthetic_rows(tat[3500:], "fr", ["azerty", "azerty", "us-intl"], TARGETS["synthetic_public"], rng, lex, "synthetic-tatoeba")
    pub += syn
    log(f"[typos_fr] synthetic (tatoeba): {len(syn)} rows")

    wc = sorted(set(sources.wicopaco()))
    rng.shuffle(wc)
    n = 0
    for w, r in wc:
        if n >= TARGETS["wicopaco"]:
            break
        if not lex.is_word(r, "fr") or lex.is_dict_word(w, "fr"):  # real-word *French* errors only are skipped
            continue
        if not lex.is_common(r, "fr", 5):
            continue
        kind = "accent" if strip_accents(w) == strip_accents(r) and w.lower() != r.lower() else "typo"
        if w.lower() == r.lower():
            continue
        priv.append(Row("", "", w, r, "fr", kind, src="wicopaco"))
        n += 1
    log(f"[typos_fr] wicopaco: {len(wc)} candidate pairs -> {n} rows")

    gh = sources.github_typo_corpus("fra", lex, allow_realword=False)
    rng.shuffle(gh)
    seen, n = set(), 0
    for e in gh:
        if n >= TARGETS["github"]:
            break
        key = (e["typed"].lower(), e["expected"].lower())
        if key in seen or not lex.is_word(e["expected"], "fr"):
            continue
        seen.add(key)
        kind = "accent" if strip_accents(e["typed"]) == strip_accents(e["expected"]) else "typo"
        priv.append(Row("", e["context_before"], e["typed"], e["expected"], "fr", kind, boundary=e["boundary"], src="github-typo-corpus"))
        n += 1
    log(f"[typos_fr] github fra: {len(gh)} candidate edits -> {n} rows")

    lz = sents.sample("leipzig", "fr", 4000, rng)
    acc2 = accent_rows(lz[:2000], TARGETS["accent_private"], 0, rng, lex, "accent-leipzig")
    syn2 = synthetic_rows(lz[2000:], "fr", ["azerty", "azerty", "us-intl"], TARGETS["synthetic_private"], rng, lex, "synthetic-leipzig")
    priv += acc2 + syn2
    log(f"[typos_fr] leipzig: {len(acc2)} accent + {len(syn2)} synthetic rows")
    return pub, priv
