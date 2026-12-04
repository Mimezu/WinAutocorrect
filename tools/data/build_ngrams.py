"""Build unigrams_{en,fr}.tsv and bigrams_{en,fr}.tsv from the Leipzig samples.

Tokenisation (per language, see M1-data.md):
- NFC, curly apostrophes -> ', lowercase.
- A token is a run of letters with inner apostrophes (EN: "don't", "i'm";
  FR: "aujourd'hui", "quelqu'un"). Hyphens separate tokens in both languages
  (the engine treats '-' as a word boundary), without breaking the bigram chain.
- FR elisions l' d' j' m' t' s' n' c' qu' jusqu' lorsqu' puisqu' quoiqu' are
  split off as their own token ("l'", "école").
- Tokens containing digits become "<num>" (so "paid 5 euros" still yields
  "<num> euros" rather than a false "paid euros").
- "<s>" is emitted at the start of every sentence. Other punctuation breaks the
  bigram chain (no bigram across ", ; : ( ) quotes dashes ...").
- Rows with count < 2 are dropped. "#total N" is the total number of counted
  tokens before pruning ("<s>" included for unigrams).
"""

from __future__ import annotations

import os
import re
import sys
import unicodedata
from collections import Counter
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # for `python -I`
from common import BUILD, LEIPZIG_EN, LEIPZIG_FR, Timer, log, write_tsv  # noqa: E402

_APOS = str.maketrans({"’": "'", "ʼ": "'", "‘": "'", "`": "'", " ": " ", " ": " ", " ": " "})
# words (letters with inner apostrophes), numbers (anything with a digit), or a single other char
_TOKEN = re.compile(r"[^\W\d_]+(?:'[^\W\d_]+)*|[^\W_]*\d[^\W_]*(?:[.,:/'-][^\W_]*\d[^\W_]*)*|\S", re.UNICODE)
_FR_ELISION = re.compile(r"^(l|d|j|m|t|s|n|c|ç|qu|jusqu|lorsqu|puisqu|quoiqu)'(.+)$")
_HAS_DIGIT = re.compile(r"\d")
MAX_TOKEN_LEN = 40


def tokenize(sentence: str, lang: str) -> list[str | None]:
    """Return tokens; None marks a chain break (punctuation)."""
    s = unicodedata.normalize("NFC", sentence).translate(_APOS).lower()
    out: list[str | None] = []
    for m in _TOKEN.finditer(s):
        tok = m.group(0)
        if _HAS_DIGIT.search(tok):
            if not out or out[-1] != "<num>":   # "1 033" -> one <num>
                out.append("<num>")
            continue
        if tok == "-" or tok == "‐":
            continue  # hyphen joins two tokens; it is neither a word nor a break
        if not tok[0].isalpha():
            out.append(None)
            continue
        if len(tok) > MAX_TOKEN_LEN:
            out.append(None)
            continue
        if lang == "fr":
            m2 = _FR_ELISION.match(tok)
            if m2:
                out.append(m2.group(1) + "'")
                tok = m2.group(2)
                # a second elision inside the same token is rare; keep remainder whole
        out.append(tok)
    return out


def count_file(path: Path, lang: str) -> tuple[Counter, Counter, int, int]:
    uni: Counter = Counter()
    bi: Counter = Counter()
    n_sent = 0
    n_tokens = 0
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            parts = line.rstrip("\n").split("\t", 1)
            text = parts[1] if len(parts) == 2 else parts[0]
            if not text:
                continue
            n_sent += 1
            prev: str | None = "<s>"
            uni["<s>"] += 1
            n_tokens += 1
            for tok in tokenize(text, lang):
                if tok is None:
                    prev = None
                    continue
                uni[tok] += 1
                n_tokens += 1
                if prev is not None:
                    bi[(prev, tok)] += 1
                prev = tok
    return uni, bi, n_sent, n_tokens


def write_ngrams(lang: str, src: Path, min_count: int = 2) -> dict:
    with Timer(f"{lang} n-grams from {src.name}"):
        uni, bi, n_sent, n_tokens = count_file(src, lang)
    total = sum(uni.values())
    assert total == n_tokens
    uni_rows = sorted(((w, c) for w, c in uni.items() if c >= min_count), key=lambda x: (-x[1], x[0]))
    bi_rows = sorted(((w1, w2, c) for (w1, w2), c in bi.items() if c >= min_count), key=lambda x: (-x[2], x[0], x[1]))
    uni_path = BUILD / f"unigrams_{lang}.tsv"
    bi_path = BUILD / f"bigrams_{lang}.tsv"
    n_uni = write_tsv(uni_path, ["word", "count"], uni_rows, extra_first_line=f"#total\t{total}")
    n_bi = write_tsv(bi_path, ["w1", "w2", "count"], bi_rows)
    rep = {
        "sentences": n_sent,
        "tokens_total": total,
        "unigram_types": len(uni),
        "unigram_rows": n_uni,
        "bigram_types": len(bi),
        "bigram_rows": n_bi,
        "bigram_tokens_covered": sum(c for _, _, c in bi_rows),
        "bigram_tokens_all": sum(bi.values()),
        "num_token_count": uni.get("<num>", 0),
        "top_unigrams": uni_rows[:15],
    }
    log(f"  {lang}: {n_sent} sentences, {total} tokens, {n_uni} unigram rows, {n_bi} bigram rows")
    del uni, bi
    return rep


def build() -> dict:
    return {"en": write_ngrams("en", LEIPZIG_EN), "fr": write_ngrams("fr", LEIPZIG_FR)}


if __name__ == "__main__":
    import json
    from common import lower_priority
    lower_priority()
    if len(sys.argv) > 1 and sys.argv[1] == "--test":
        for s, lang in [("L'école d'Hélène n'est pas à Paris, aujourd'hui ; qu'il s'en aille jusqu'à l'aube ! C'est peut-être 1 033 euros (12,5 %) a-t-il dit.", "fr"),
                        ("I'm sure the O'Brien–Smith plan — well-known since 1999 — doesn't \"work\", you know.", "en")]:
            print(lang, tokenize(s, lang))
        sys.exit(0)
    json.dump(build(), sys.stdout, indent=1, ensure_ascii=False)
