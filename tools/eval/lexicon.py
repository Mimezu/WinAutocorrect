"""Word knowledge for building test sets: what is a real EN/FR word, how common it is.

Sources, all read-only:
  - data/build/lexicon.tsv (the pipeline output, if it exists yet)
  - data/raw/lexique383/Lexique383.zip  (FR forms + frequency, CC BY-SA 4.0)
  - data/raw/leipzig_*/…-words.txt       (word counts from 300K news sentences)
  - data/eval-src/tatoeba/*_sentences.tsv.bz2 (word counts from conversational sentences)
Counts are cached in data/eval-src/_cache/ so a rebuild is fast.

This is a *builder-side* approximation of the engine's lexicon. It is only used to
decide things like "is this gold a real word", "is this typo a non-word", "is this
capitalised token a common word rather than a name".
"""
from __future__ import annotations

import bz2
import io
import tarfile
import zipfile
from collections import Counter, defaultdict

from evalcommon import BUILD, CACHE, EVAL_SRC, RAW, WORD_RE, log, strip_accents

TATOEBA = {"en": EVAL_SRC / "tatoeba" / "eng_sentences.tsv.bz2", "fr": EVAL_SRC / "tatoeba" / "fra_sentences.tsv.bz2"}
LEIPZIG_DIR = {"en": RAW / "leipzig_en", "fr": RAW / "leipzig_fr"}


def _leipzig_tar(lang):
    d = LEIPZIG_DIR[lang]
    if not d.is_dir():
        return None
    tars = sorted(d.glob("*.tar.gz"))
    return tars[0] if tars else None


def iter_leipzig_sentences(lang: str):
    """Yield sentences from the Leipzig sample, or nothing if the tarball is missing/incomplete."""
    t = _leipzig_tar(lang)
    if t is None:
        return
    try:
        with tarfile.open(t, "r:gz") as tf:
            for m in tf:
                if m.name.endswith("-sentences.txt"):
                    f = tf.extractfile(m)
                    for line in io.TextIOWrapper(f, encoding="utf-8", errors="replace"):
                        parts = line.rstrip("\n").split("\t", 1)
                        if len(parts) == 2:
                            yield parts[1]
                    return
    except Exception as e:  # partial download by the other agent, etc.
        log(f"[lexicon] Leipzig {lang} unreadable ({e}); skipping")


def _leipzig_words(lang: str) -> Counter:
    c: Counter = Counter()
    t = _leipzig_tar(lang)
    if t is None:
        return c
    try:
        with tarfile.open(t, "r:gz") as tf:
            for m in tf:
                if m.name.endswith("-words.txt"):
                    f = tf.extractfile(m)
                    for line in io.TextIOWrapper(f, encoding="utf-8", errors="replace"):
                        parts = line.rstrip("\n").split("\t")
                        if len(parts) >= 3 and WORD_RE.fullmatch(parts[1]):
                            c[parts[1].lower()] += int(parts[2])
                    break
    except Exception as e:
        log(f"[lexicon] Leipzig {lang} words unreadable ({e}); skipping")
    return c


def iter_tatoeba_sentences(lang: str):
    p = TATOEBA[lang]
    if not p.exists():
        return
    with bz2.open(p, "rt", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            parts = line.rstrip("\n").split("\t")
            if len(parts) >= 3:
                yield parts[2]


def _tatoeba_words(lang: str) -> Counter:
    c: Counter = Counter()
    for s in iter_tatoeba_sentences(lang):
        for m in WORD_RE.finditer(s):
            c[m.group(0).lower()] += 1
    return c


def _lexique_forms() -> Counter:
    """FR forms from Lexique 3.83 with their film frequency (per million, as float*100 -> int)."""
    c: Counter = Counter()
    z = RAW / "lexique383" / "Lexique383.zip"
    if not z.exists():
        return c
    try:
        with zipfile.ZipFile(z) as zf:
            name = next(n for n in zf.namelist() if n.endswith("Lexique383.tsv"))
            with zf.open(name) as fh:
                t = io.TextIOWrapper(fh, encoding="utf-8")
                header = t.readline().rstrip("\n").split("\t")
                io_ = header.index("ortho")
                if_ = header.index("freqfilms2")
                for line in t:
                    parts = line.rstrip("\n").split("\t")
                    if len(parts) <= max(io_, if_):
                        continue
                    w = parts[io_]
                    if not WORD_RE.fullmatch(w) or " " in w:
                        continue
                    try:
                        f = float(parts[if_])
                    except ValueError:
                        f = 0.0
                    c[w.lower()] += int(f * 100) + 1
    except Exception as e:
        log(f"[lexicon] Lexique unreadable ({e}); skipping")
    return c


def _build_lexicon_tsv() -> dict[str, Counter]:
    out = {"en": Counter(), "fr": Counter()}
    p = BUILD / "lexicon.tsv"
    if not p.exists():
        return out
    try:
        with open(p, encoding="utf-8") as fh:
            fh.readline()
            for line in fh:
                parts = line.rstrip("\n").split("\t")
                if len(parts) >= 3 and parts[1] in out:
                    try:
                        fpm = float(parts[2])
                    except ValueError:
                        fpm = 0.0
                    out[parts[1]][parts[0].lower()] += int(fpm * 100) + 1
    except Exception as e:
        log(f"[lexicon] data/build/lexicon.tsv unreadable ({e}); skipping")
    return out


def _load_cached(name: str, builder) -> Counter:
    CACHE.mkdir(parents=True, exist_ok=True)
    p = CACHE / f"{name}.tsv"
    if p.exists():
        c: Counter = Counter()
        with open(p, encoding="utf-8") as fh:
            for line in fh:
                w, n = line.rstrip("\n").split("\t")
                c[w] = int(n)
        return c
    log(f"[lexicon] building {name} …")
    c = builder()
    with open(p, "w", encoding="utf-8", newline="\n") as fh:
        for w, n in c.most_common():
            fh.write(f"{w}\t{n}\n")
    return c


class Lexicon:
    def __init__(self):
        self.tatoeba = {l: _load_cached(f"words_tatoeba_{l}", lambda l=l: _tatoeba_words(l)) for l in ("en", "fr")}
        self.leipzig = {l: _load_cached(f"words_leipzig_{l}", lambda l=l: _leipzig_words(l)) for l in ("en", "fr")}
        self.lexique = _load_cached("words_lexique_fr", _lexique_forms)
        self.build = _build_lexicon_tsv()
        # "known" = seen often enough somewhere that it is a real word, not a one-off typo
        self.known: dict[str, set[str]] = {}
        for l in ("en", "fr"):
            s = {w for w, n in self.tatoeba[l].items() if n >= 3}
            s |= {w for w, n in self.leipzig[l].items() if n >= 3}
            s |= set(self.build[l])
            if l == "fr":
                s |= set(self.lexique)
            self.known[l] = s
        self.known_any = self.known["en"] | self.known["fr"]
        # accent skeleton index for FR: ecole -> {école}
        self.skeleton: dict[str, set[str]] = defaultdict(set)
        for w in self.known["fr"]:
            sk = strip_accents(w)
            if sk != w:
                self.skeleton[sk].add(w)
        log(f"[lexicon] known en={len(self.known['en'])} fr={len(self.known['fr'])}"
            f" (tatoeba en={len(self.tatoeba['en'])} fr={len(self.tatoeba['fr'])},"
            f" leipzig en={len(self.leipzig['en'])} fr={len(self.leipzig['fr'])}, lexique={len(self.lexique)},"
            f" build en={len(self.build['en'])} fr={len(self.build['fr'])})")

    def is_word(self, w: str, lang: str | None = None) -> bool:
        w = w.lower().replace("’", "'")
        if lang is None:
            return w in self.known_any
        return w in self.known[lang]

    def is_strict_word(self, w: str, lang: str | None = None) -> bool:
        """A real word by a well-edited source only (Lexique, Leipzig news, the pipeline lexicon).

        Tatoeba is user-written and contains unaccented typos ("ecole", "ca"), so it does not count
        here except at a high frequency. Use this to decide real-word vs non-word; use is_word
        (permissive) to guarantee that a generated typo is a non-word.
        """
        w = w.lower()
        langs = (lang,) if lang else ("en", "fr")
        for l in langs:
            if w in self.build[l] or self.leipzig[l].get(w, 0) >= 20 or self.tatoeba[l].get(w, 0) >= 50:
                return True
            if l == "fr" and w in self.lexique:
                return True
        return False

    def is_dict_word(self, w: str, lang: str) -> bool:
        """In a dictionary of `lang` (pipeline lexicon, Lexique for FR), ignoring corpus counts.

        Use this for "is the typed form a real word *of this language*": corpus counts would call
        "etre" or "ca" French because people type them unaccented, and would call "meme", "tres"
        French because they are English words quoted in French text.
        """
        w = w.lower().replace("’", "'")
        if w in self.build[lang]:
            return True
        if lang == "fr" and w in self.lexique:
            return True
        if lang == "en" and not self.build["en"] and self.leipzig["en"].get(w, 0) >= 20:
            return True  # fallback while data/build/lexicon.tsv does not exist yet
        return False

    def count(self, w: str, lang: str) -> int:
        w = w.lower().replace("’", "'")
        return self.tatoeba[lang].get(w, 0) + self.leipzig[lang].get(w, 0)

    def is_common(self, w: str, lang: str, min_count: int = 20) -> bool:
        w = w.lower()
        if self.count(w, lang) >= min_count:
            return True
        if lang == "fr" and self.lexique.get(w, 0) >= 100:  # >= ~1 per million in films
            return True
        return False

    def only_in(self, w: str, lang: str) -> bool:
        """Clearly a word of `lang` and not of the other language, by corpus counts.

        Set membership is useless here: the French dictionary lists hundreds of anglicisms and
        Tatoeba FR contains English sentences fragments, so most English words are "known" in FR.
        """
        other = "fr" if lang == "en" else "en"
        w = w.lower().replace("’", "'")
        a, b = self.count(w, lang), self.count(w, other)
        return a >= 10 and b * 50 <= a
