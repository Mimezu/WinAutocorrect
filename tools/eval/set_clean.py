"""Set 6: clean text files (no word may change).

data/eval/clean_en.txt, clean_fr.txt   Tatoeba sentences (CC BY 2.0 FR), conversational, all words known
data/eval/clean_mixed.txt              the accepted LLM-generated mixed sentences
data/eval-private/clean_user.txt       placeholder for the user's own writing (never written by the build)
"""
from __future__ import annotations

import random

from evalcommon import EVAL_PRIV, WORD_RE, log, write_text

TARGET_WORDS = 4000
PLACEHOLDER = [
    "# clean_user.txt: the user's own writing (Discord exports, documents, notes).",
    "# Private: never committed. Paste or export real text below this header; every word must stay unchanged.",
    "# Lines starting with '#' are comments for the eval harness to skip.",
    "",
]


def paragraphs(sents: list[str], per_line: int = 5) -> list[str]:
    return [" ".join(sents[i : i + per_line]) for i in range(0, len(sents), per_line)]


def build(sents, rng: random.Random) -> dict[str, list[str]]:
    out = {}
    for lang in ("en", "fr"):
        pool = sents.sample("tatoeba", lang, 1500, rng)
        chosen, words = [], 0
        for s in pool:
            if words >= TARGET_WORDS:
                break
            # stricter than the sets: every word fairly common, so Tatoeba's own typos stay out
            if not sents.all_known(s, lang, min_count=8):
                continue
            chosen.append(s)
            words += len(WORD_RE.findall(s))
        out[lang] = paragraphs(chosen)
        log(f"[clean] {lang}: {len(chosen)} sentences, {words} words")
    return out


def write_placeholder() -> None:
    p = EVAL_PRIV / "clean_user.txt"
    if not p.exists():
        write_text(p, PLACEHOLDER)
