"""Clean sentence pools (Tatoeba, Leipzig) with seeded sampling and caching."""
from __future__ import annotations

import random
import re

from evalcommon import CACHE, WORD_RE, clean_field, log, nfc
from lexicon import Lexicon, iter_leipzig_sentences, iter_tatoeba_sentences

BAD_CHARS_RE = re.compile(r"[\d@#/\\:_<>\[\]{}|=*~^`$%&+]")
END_RE = re.compile(r"[.!?…]$")
POOL_SIZE = 40000
# Tatoeba's stock first names appear in a third of its sentences; keep them out of the pools.
STOCK_NAMES_RE = re.compile(r"\b(Tom|Mary|Sami|Layla|Fadil|Mennad|Baya|Yanni|Marika|Dima|Rima|Ziri|Taninna|Skura|Dan|Linda|Ken)\b")


def _candidate(s: str, min_words: int, max_words: int) -> bool:
    s = s.strip()
    if not s or BAD_CHARS_RE.search(s) or '"' in s or "«" in s or "(" in s:
        return False
    if not END_RE.search(s) or not s[0].isupper() or STOCK_NAMES_RE.search(s):
        return False
    n = len(WORD_RE.findall(s))
    return min_words <= n <= max_words


def _pool(name: str, iterator, seed: int, min_words: int, max_words: int) -> list[str]:
    """Reservoir-sample POOL_SIZE candidate sentences once and cache them."""
    CACHE.mkdir(parents=True, exist_ok=True)
    p = CACHE / f"sentences_{name}.txt"
    if p.exists():
        return [l.rstrip("\n") for l in open(p, encoding="utf-8") if l.strip()]
    log(f"[sentences] sampling {name} …")
    rng = random.Random(seed)
    pool: list[str] = []
    n = 0
    for s in iterator:
        s = clean_field(nfc(s), max_len=400)
        if not _candidate(s, min_words, max_words):
            continue
        n += 1
        if len(pool) < POOL_SIZE:
            pool.append(s)
        else:
            j = rng.randrange(n)
            if j < POOL_SIZE:
                pool[j] = s
    with open(p, "w", encoding="utf-8", newline="\n") as fh:
        for s in pool:
            fh.write(s + "\n")
    log(f"[sentences] {name}: {len(pool)} of {n} candidates kept")
    return pool


class Sentences:
    def __init__(self, lex: Lexicon, seed: int = 20261203):
        self.lex = lex
        self.tatoeba = {
            "en": _pool("tatoeba_en", iter_tatoeba_sentences("en"), seed, 4, 18),
            "fr": _pool("tatoeba_fr", iter_tatoeba_sentences("fr"), seed + 1, 4, 18),
        }
        self.leipzig = {
            "en": _pool("leipzig_en", iter_leipzig_sentences("en"), seed + 2, 6, 22),
            "fr": _pool("leipzig_fr", iter_leipzig_sentences("fr"), seed + 3, 6, 22),
        }

    def all_known(self, s: str, lang: str, min_count: int = 3) -> bool:
        """Every word is a known word of `lang` (filters Tatoeba's own typos and names)."""
        for w in WORD_RE.findall(s):
            wl = w.lower()
            if not self.lex.is_word(wl, lang):
                return False
            if self.lex.count(wl, lang) < min_count and self.lex.lexique.get(wl, 0) < 50:
                return False
        return True

    def sample(self, source: str, lang: str, n: int, rng: random.Random, strict: bool = True,
               exclude: set[str] | None = None) -> list[str]:
        pool = (self.tatoeba if source == "tatoeba" else self.leipzig)[lang]
        if not pool:
            return []
        idx = list(range(len(pool)))
        rng.shuffle(idx)
        out, seen = [], set(exclude or ())
        for i in idx:
            s = pool[i]
            k = s.lower()
            if k in seen:
                continue
            if strict and not self.all_known(s, lang):
                continue
            seen.add(k)
            out.append(s)
            if len(out) >= n:
                break
        return out
