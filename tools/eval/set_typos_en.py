"""Set 1: English typing errors.

public  data/eval/typos_en.tsv         Wikipedia LCM pairs (CC BY-SA) + synthetic keyboard typos
                                       on Tatoeba sentences (CC BY 2.0 FR)
private data/eval-private/typos_en.tsv GitHub Typo Corpus (repo licenses), Norvig test sets and
                                       Mitton's aspell/wikipedia lists (CC BY-NC-SA), synthetic
                                       typos on Leipzig sentences
"""
from __future__ import annotations

import random

import sources
from evalcommon import Row, boundary_after, context_before, log, tokens_with_spans
from keyboard import make_typo

TARGETS = {"github": 1000, "github_realword": 100, "norvig": 400, "wikipedia": 350, "mitton": 150,
           "synthetic_public": 300, "synthetic_private": 300}


def synthetic_rows(sents: list[str], lang: str, layouts: list[str], n: int, rng: random.Random, lex, src: str,
                   min_len: int = 4) -> list[Row]:
    """One keyboard typo per sentence, on a word of >= min_len letters, non-word result guaranteed."""
    rows = []
    for s in sents:
        if len(rows) >= n:
            break
        toks = [(w, a, b) for w, a, b in tokens_with_spans(s) if w.isalpha() and len(w) >= min_len]
        if not toks:
            continue
        w, a, b = rng.choice(toks)
        if not lex.is_word(w, lang):
            continue
        layout = rng.choice(layouts)
        t = make_typo(w, rng, layout, lex.is_word)
        if t is None:
            continue
        rows.append(Row("", context_before(s, a), t, w, lang, "typo", boundary=boundary_after(s, b), layout=layout, src=src))
    return rows


def _pairs_rows(pairs, lang, src, n, rng, lex, kind_for=None) -> list[Row]:
    pairs = sorted(set(pairs))
    rng.shuffle(pairs)
    rows = []
    for w, r in pairs:
        if len(rows) >= n:
            break
        if not lex.is_word(r, lang):  # gold must be a real word we know about
            continue
        if lex.is_strict_word(w, lang):  # real-word error (in this language): not for this set
            continue
        rows.append(Row("", "", w, r, lang, "typo", src=src))
    return rows


def build(lex, sents, rng: random.Random) -> tuple[list[Row], list[Row]]:
    pub: list[Row] = []
    priv: list[Row] = []

    wiki = sources.wikipedia_lcm()
    pub += _pairs_rows(wiki, "en", "wikipedia-lcm", TARGETS["wikipedia"], rng, lex)
    log(f"[typos_en] wikipedia: {len(wiki)} usable pairs -> {len(pub)} rows")

    tat = sents.sample("tatoeba", "en", 3000, rng)
    syn = synthetic_rows(tat, "en", ["us-intl"], TARGETS["synthetic_public"], rng, lex, "synthetic-tatoeba")
    pub += syn
    log(f"[typos_en] synthetic (tatoeba, us-intl): {len(syn)} rows")

    gh = sources.github_typo_corpus("eng", lex)
    rng.shuffle(gh)
    seen = set()
    n_typo = n_real = 0
    for e in gh:
        key = (e["typed"].lower(), e["expected"].lower())
        if key in seen or not lex.is_word(e["expected"], "en"):
            continue
        if e["realword"]:
            if n_real >= TARGETS["github_realword"]:
                continue
            n_real += 1
            kind = "realword"
        else:
            if n_typo >= TARGETS["github"]:
                continue
            n_typo += 1
            kind = "typo"
        seen.add(key)
        priv.append(Row("", e["context_before"], e["typed"], e["expected"], "en", kind, boundary=e["boundary"], src="github-typo-corpus"))
    log(f"[typos_en] github: {len(gh)} candidate edits -> {n_typo} typo + {n_real} realword rows")

    nv = sources.norvig()
    r_nv = _pairs_rows(nv, "en", "norvig", TARGETS["norvig"], rng, lex)
    priv += r_nv
    log(f"[typos_en] norvig: {len(nv)} pairs -> {len(r_nv)} rows")

    bk = sources.birkbeck(("aspell.dat", "wikipedia.dat"))
    for name, pairs in bk.items():
        r = _pairs_rows(pairs, "en", f"mitton-{name.split('.')[0]}", TARGETS["mitton"], rng, lex)
        priv += r
        log(f"[typos_en] {name}: {len(pairs)} pairs -> {len(r)} rows")

    lz = sents.sample("leipzig", "en", 3000, rng)
    syn2 = synthetic_rows(lz, "en", ["us-intl"], TARGETS["synthetic_private"], rng, lex, "synthetic-leipzig")
    priv += syn2
    log(f"[typos_en] synthetic (leipzig, us-intl): {len(syn2)} rows")
    return pub, priv
