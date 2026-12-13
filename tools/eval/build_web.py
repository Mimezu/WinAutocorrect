"""Builds the real-text English sets of sent-eval's `web` suite.

Real sentences, one realistic mistake per error row, and a share left clean: what people type
in mail, chat, reviews, forums and the news, with the abbreviations, acronyms, slang and
expressive spellings (`b/c`, `ASAP`, `thru`, `ur`, `sooooo`) that must survive untouched.

  public   data/eval/web_en.tsv            UD English Web Treebank (CC BY-SA 4.0): mail,
                                           reviews, forums, blogs; its own annotated typos
  private  data/eval-private/web_en.tsv    GUM (CC BY-NC-SA: conversation, vlogs, how-to,
                                           fiction), Leipzig news, Tatoeba, GitHub Typo Corpus
                                           lines, Birkbeck misspellings (non-commercial or
                                           unstated licenses: never distributed)

Error types (the word is chosen among lower-case dictionary words of 3+ letters; the result
must be a non-word, else the row is `realword`):
  swap        two neighbouring letters swapped        (form -> from is realword, not here)
  key         a letter typed with a neighbouring key   (QWERTY)
  drop        a letter left out
  double      a letter typed twice
  extra       a neighbouring key pressed with the right one
  apostrophe  a contraction without its apostrophe     (dont; its/were/ill are realword)
  misspell    a real human misspelling of the word     (Wikipedia list; Birkbeck in private)
  typo-real   a typo the corpus authors left in the text (EWT's Typo=Yes + CorrectForm;
              GitHub Typo Corpus fixes)
  realword    a slip that made another real word       (reported apart: no spelling check
              can see it, only the sentence check)

Rows: `id=…;lang=en;type=…;word=N;split=dev|test;src=…<TAB>typed<TAB>clean`, word = index of the
wrong whitespace token. A sentence and all its rows share one split (by a hash of the text).
Deterministic for a seed. Run: python tools/eval/build_web.py [--seed N]
"""
from __future__ import annotations

import argparse
import bz2
import gzip
import hashlib
import json
import random
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from evalcommon import EVAL_PRIV, EVAL_PUB, EVAL_SRC, nfc, set_low_priority  # noqa: E402
from keyboard import neighbours  # noqa: E402
from lexicon import Lexicon, iter_leipzig_sentences  # noqa: E402
from sources import birkbeck, wikipedia_lcm  # noqa: E402

CORE_RE = re.compile(r"^([^\w']*)([\w'’-]*?)([^\w]*)$")
LOWER_RE = re.compile(r"^[a-z]+$")
CONTRACTION_RE = re.compile(r"^[A-Za-z]+['’](?:t|s|m|re|ve|ll|d)$")
NB = neighbours("us-intl")

HEADER_PUB = """# WinAutocorrect real-text English set (sent-eval --suite web), built by tools/eval/build_web.py.
# Sentences: Universal Dependencies English Web Treebank (UD_English-EWT), CC BY-SA 4.0
# (https://github.com/UniversalDependencies/UD_English-EWT; Silveira et al. 2014, LDC2012T13 source
# texts: weblogs, newsgroups, emails, reviews, Yahoo! Answers). This file is therefore CC BY-SA 4.0.
# Misspelling pairs: Wikipedia "Lists of common misspellings/For machines", CC BY-SA 4.0.
# Rows tagged src=chat: chat messages written for this project (no third-party text).
# Columns: tags<TAB>typed<TAB>clean. One mistake per error row; clean rows must come out untouched.
"""
HEADER_PRIV = """# WinAutocorrect real-text English set, PRIVATE (never distributed): GUM (CC BY-NC-SA 4.0),
# Leipzig news 2024 (non-commercial), Tatoeba, GitHub Typo Corpus (repository licenses), Birkbeck
# misspellings (CC BY-NC-SA 3.0). Built by tools/eval/build_web.py.
"""


def split_of(text: str) -> str:
    return "dev" if hashlib.md5(text.encode("utf-8")).digest()[0] % 2 == 0 else "test"


def core_of(tok: str):
    """(lead, core, tail) of a whitespace token: `"Hello,` -> ('"', 'Hello', ',')."""
    m = CORE_RE.match(tok)
    if not m:
        return None
    return m.group(1), m.group(2), m.group(3)


def ok_sentence(s: str) -> bool:
    n = len(s.split())
    return 4 <= n <= 40 and len(s) <= 300 and "\t" not in s


# --- sources -------------------------------------------------------------------------------

def conllu_sentences(paths):
    """(text, typos) per sentence: typos = [(ws_index, typed_token, corrected_token)], or None
    when the sentence has something we cannot map (a typo inside a multi-word token, a
    `goeswith` split word, a text that does not rebuild)."""
    for p in paths:
        sent_text, units, bad = None, [], False
        with open(p, encoding="utf-8") as fh:
            for line in fh:
                line = line.rstrip("\n")
                if line.startswith("# text = "):
                    sent_text = nfc(line[len("# text = "):])
                    continue
                if line.startswith("#"):
                    continue
                if not line.strip():
                    if sent_text is not None and units:
                        yield from _finish(sent_text, units, bad)
                    sent_text, units, bad = None, [], False
                    continue
                c = line.split("\t")
                if len(c) < 10:
                    continue
                tid, form, feats, deprel, misc = c[0], c[1], c[5], c[7], c[9]
                if "." in tid:
                    continue  # empty nodes
                if deprel == "goeswith":
                    bad = True
                typo = "Typo=Yes" in feats
                m = re.search(r"CorrectForm=([^|]*)", misc)
                correct = m.group(1) if m else None
                space = "SpaceAfter=No" not in misc
                if "-" in tid:
                    a, b = (int(x) for x in tid.split("-"))
                    units.append({"form": form, "space": space, "typo": False, "correct": None, "span": (a, b)})
                    continue
                n = int(tid)
                if units and units[-1].get("span") and units[-1]["span"][0] <= n <= units[-1]["span"][1]:
                    if typo:
                        bad = True  # a typo inside a multi-word token (dont -> do nt)
                    continue
                units.append({"form": form, "space": space, "typo": typo, "correct": correct, "span": None})
        if sent_text is not None and units:
            yield from _finish(sent_text, units, bad)


def _finish(text, units, bad):
    ws_tokens, cur, typos = [], "", []
    cur_typo = None
    for u in units:
        if u["typo"]:
            cur_typo = (len(ws_tokens), cur, u["form"], u["correct"])
        cur += u["form"]
        if u["space"]:
            if cur_typo:
                typos.append((cur_typo, cur))
                cur_typo = None
            ws_tokens.append(cur)
            cur = ""
    if cur:
        if cur_typo:
            typos.append((cur_typo, cur))
        ws_tokens.append(cur)
    if " ".join(ws_tokens) != " ".join(text.split()):
        yield " ".join(text.split()), None
        return
    out = []
    for (idx, prefix, form, correct), whole in typos:
        if bad or not correct or " " in correct or not correct.strip():
            yield " ".join(ws_tokens), None
            return
        out.append((idx, whole, prefix + correct + whole[len(prefix) + len(form):]))
    yield " ".join(ws_tokens), (None if bad else out)


def github_lines(lex: Lexicon, limit: int, rng: random.Random):
    """Whole lines from the GitHub Typo Corpus where one whitespace token was fixed."""
    p = EVAL_SRC / "github-typo-corpus" / "github-typo-corpus.v1.0.0.jsonl.gz"
    pool = []
    with gzip.open(p, "rt", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            d = json.loads(line)
            for e in d.get("edits", []):
                src, tgt = e.get("src", {}), e.get("tgt", {})
                if src.get("lang") != "eng" or not e.get("is_typo"):
                    continue
                path = src.get("path", "").lower()
                if not path.endswith((".md", ".txt", ".rst")) and "readme" not in path:
                    continue
                s, t = " ".join(nfc(src.get("text", "")).split()), " ".join(nfc(tgt.get("text", "")).split())
                if not ok_sentence(s) or not s[:1].isalpha() or any(ch in s for ch in "`<>{}|[]#*_"):
                    continue
                a, b = s.split(), t.split()
                if len(a) != len(b):
                    continue
                diff = [i for i, (x, y) in enumerate(zip(a, b)) if x != y]
                if len(diff) != 1:
                    continue
                i = diff[0]
                ca, cb = core_of(a[i]), core_of(b[i])
                if not ca or not cb or ca[0] != cb[0] or ca[2] != cb[2]:
                    continue
                w, r = ca[1], cb[1]
                if not w.isalpha() or not r.isalpha() or not w.islower() or w.lower() == r.lower() or len(r) < 3:
                    continue
                pool.append((s, t, i, lex.is_word(w.lower())))
    rng.shuffle(pool)
    return pool[:limit]


# --- making mistakes -----------------------------------------------------------------------

def slip(word: str, kind: str, rng: random.Random) -> str | None:
    n = len(word)
    if kind == "swap":
        idx = [i for i in range(n - 1) if word[i] != word[i + 1]]
        if not idx:
            return None
        i = rng.choice(idx)
        return word[:i] + word[i + 1] + word[i] + word[i + 2:]
    if kind == "key":
        idx = [i for i, c in enumerate(word) if c in NB]
        if not idx:
            return None
        i = rng.choice(idx)
        return word[:i] + rng.choice(NB[word[i]]) + word[i + 1:]
    if kind == "drop":
        if n < 4:
            return None
        i = rng.randrange(1, n)
        return word[:i] + word[i + 1:]
    if kind == "double":
        i = rng.randrange(n)
        return word[: i + 1] + word[i] + word[i + 1:]
    if kind == "extra":
        idx = [i for i, c in enumerate(word) if c in NB]
        if not idx:
            return None
        i = rng.choice(idx)
        ins = rng.choice(NB[word[i]])
        return word[:i] + ins + word[i:] if rng.random() < 0.5 else word[: i + 1] + ins + word[i + 1:]
    return None


SLIPS = ["swap", "key", "drop", "double", "extra"]


def candidates(tokens, lex):
    """Indexes of tokens whose core is a lower-case English word of 3+ letters."""
    out = []
    for i, t in enumerate(tokens):
        c = core_of(t)
        if not c:
            continue
        core = c[1]
        if LOWER_RE.match(core) and len(core) >= 3 and lex.is_strict_word(core, "en"):
            out.append(i)
    return out


def with_core(tok: str, new_core: str) -> str:
    lead, _, tail = core_of(tok)
    return lead + new_core + tail


def error_rows(sentence: str, lex: Lexicon, misspell: dict, rng: random.Random, kinds):
    """At most one row per error type for this sentence: (type, typed, word_index)."""
    toks = sentence.split()
    cands = candidates(toks, lex)
    out = []
    for kind in kinds:
        if kind in SLIPS:
            if not cands:
                continue
            for _ in range(6):
                i = rng.choice(cands)
                core = core_of(toks[i])[1]
                t = slip(core, kind, rng)
                if not t or t == core:
                    continue
                typed = toks[:i] + [with_core(toks[i], t)] + toks[i + 1:]
                out.append(("realword" if lex.is_word(t) else kind, " ".join(typed), i))
                break
        elif kind == "apostrophe":
            # (lower-case words and I'm/I'll only: a capitalised word is a name the app never
            # touches, and "Irans" may be the plural of a family name as well as "Iran's")
            idx = [i for i, t in enumerate(toks) if core_of(t) and CONTRACTION_RE.match(core_of(t)[1]) and (core_of(t)[1][0].islower() or core_of(t)[1][:2] in ("I'", "I’"))]
            if not idx:
                continue
            i = rng.choice(idx)
            core = core_of(toks[i])[1]
            t = core.replace("'", "").replace("’", "")
            typed = toks[:i] + [with_core(toks[i], t)] + toks[i + 1:]
            out.append(("realword" if lex.is_word(t.lower()) else "apostrophe", " ".join(typed), i))
        elif kind == "misspell":
            idx = [i for i in cands if core_of(toks[i])[1] in misspell]
            if not idx:
                continue
            i = rng.choice(idx)
            core = core_of(toks[i])[1]
            wrongs = [w for w in misspell[core] if not lex.is_word(w.lower())]
            if not wrongs:
                continue
            typed = toks[:i] + [with_core(toks[i], rng.choice(wrongs))] + toks[i + 1:]
            out.append(("misspell", " ".join(typed), i))
    return out


# --- writing -------------------------------------------------------------------------------

class Writer:
    def __init__(self, prefix: str):
        self.prefix, self.lines, self.counts = prefix, [], {}

    def add(self, kind: str, typed: str, clean: str, word: int, src: str):
        self.counts[(src, kind)] = self.counts.get((src, kind), 0) + 1
        n = len(self.lines) + 1
        self.lines.append(f"id={self.prefix}-{n:05};lang=en;type={kind};word={word};split={split_of(clean)};src={src}\t{typed}\t{clean}")

    def write(self, path: Path, header: str):
        path.write_text(header + "\n".join(self.lines) + "\n", encoding="utf-8")
        total = {}
        for (src, kind), n in self.counts.items():
            total[kind] = total.get(kind, 0) + n
        print(f"{path}: {len(self.lines)} rows {dict(sorted(total.items()))}")


def known_misspelling(sentence: str, wrong_to_right: dict, lex: Lexicon):
    """(index, fixed token) of the one word of the text that is a listed misspelling (a typo
    the authors left: `resturant`), or None; "many" when there are several."""
    found = []
    for i, t in enumerate(sentence.split()):
        c = core_of(t)
        if c and c[1].islower() and c[1] in wrong_to_right and not lex.is_word(c[1]):
            found.append((i, c[0] + wrong_to_right[c[1]] + c[2]))
    return found[0] if len(found) == 1 else ("many" if found else None)


def take_source(w: Writer, src: str, sentences, lex, misspell, rng, n_clean: int, n_per_type: int, kinds, wrong_to_right=None):
    sentences = [s for s in sentences if ok_sentence(s)]
    rng.shuffle(sentences)
    if wrong_to_right:
        kept = []
        for s in sentences:
            k = known_misspelling(s, wrong_to_right, lex)
            if k is None:
                kept.append(s)
            elif k != "many":
                i, fixed = k
                toks = s.split()
                w.add("typo-real", s, " ".join(toks[:i] + [fixed] + toks[i + 1:]), i, src)
        sentences = kept
    clean_part, error_part = sentences[:n_clean], sentences[n_clean:]
    for s in clean_part:
        w.add("clean", s, s, 0, src)
    have: dict[str, int] = {}
    for s in error_part:
        for kind, typed, i in error_rows(s, lex, misspell, rng, kinds):
            cap = n_per_type if kind != "realword" else n_per_type // 2
            if have.get(kind, 0) >= cap:
                continue
            have[kind] = have.get(kind, 0) + 1
            w.add(kind, typed, s, i, src)
        if all(have.get(k, 0) >= n_per_type for k in kinds):
            break


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--seed", type=int, default=2026)
    args = ap.parse_args()
    set_low_priority()
    lex = Lexicon()
    rng = random.Random(args.seed)
    kinds = SLIPS + ["apostrophe", "misspell"]

    # public: EWT
    lcm: dict[str, list[str]] = {}
    for wrong, right in wikipedia_lcm():
        if right.islower():
            lcm.setdefault(right, []).append(wrong.lower())
    ewt = list(conllu_sentences(sorted((EVAL_SRC / "ud-ewt").glob("*.conllu"))))
    pub = Writer("web")
    clean_ewt = [s for s, typos in ewt if typos == []]
    wrong_to_right = {}
    for wrong, right in wikipedia_lcm():
        if right.islower() and wrong.islower():
            wrong_to_right.setdefault(wrong, right)
    take_source(pub, "ewt", clean_ewt, lex, lcm, rng, 1500, 300, kinds, wrong_to_right)
    n_real = 0
    for s, typos in ewt:
        if not typos or len(typos) != 1 or not ok_sentence(s):
            continue
        idx, typed_tok, fixed_tok = typos[0]
        toks = s.split()
        clean = " ".join(toks[:idx] + [fixed_tok] + toks[idx + 1:])
        tc, fc = core_of(typed_tok), core_of(fixed_tok)
        # (a capitalised word is a name to the app: never respelled, by design)
        if not tc or not fc or not fc[1].replace("'", "").isalpha() or not tc[1].islower():
            continue
        kind = "realword" if lex.is_word(tc[1].lower()) else "typo-real"
        pub.add(kind, s, clean, idx, "ewt")
        n_real += 1
    # chat messages written for this project (tools/eval/generated/chat_en.txt): slang,
    # abbreviations, acronyms and stretched spellings that must survive; mistakes go into the
    # ordinary words only
    chat = [l.strip() for l in open(Path(__file__).resolve().parent / "generated" / "chat_en.txt", encoding="utf-8") if l.strip()]
    take_source(pub, "chat", chat, lex, lcm, rng, 400, 40, kinds)
    pub.write(EVAL_PUB / "web_en.tsv", HEADER_PUB)

    # private: GUM, news, Tatoeba, GitHub lines; Birkbeck misspellings on top of the list
    priv = Writer("webp")
    bb: dict[str, list[str]] = {k: list(v) for k, v in lcm.items()}
    for pairs in birkbeck().values():
        for wrong, right in pairs:
            if right.islower() and wrong.isalpha():
                bb.setdefault(right, []).append(wrong.lower())
    gum = [s for s, typos in conllu_sentences(sorted((EVAL_SRC / "ud-gum").glob("*.conllu"))) if typos == []]
    take_source(priv, "gum", gum, lex, bb, rng, 1000, 150, kinds, wrong_to_right)
    news = []
    for k, s in enumerate(iter_leipzig_sentences("en")):
        news.append(" ".join(nfc(s).split()))
        if k >= 60000:
            break
    take_source(priv, "news", news, lex, bb, rng, 400, 80, kinds, wrong_to_right)
    tat = []
    with bz2.open(EVAL_SRC / "tatoeba" / "eng_sentences.tsv.bz2", "rt", encoding="utf-8", errors="replace") as fh:
        for k, line in enumerate(fh):
            parts = line.rstrip("\n").split("\t")
            if len(parts) >= 3:
                tat.append(" ".join(nfc(parts[2]).split()))
            if k >= 300000:
                break
    take_source(priv, "tatoeba", tat, lex, bb, rng, 400, 80, kinds, wrong_to_right)
    for s, t, i, realword in github_lines(lex, 600, rng):
        priv.add("realword" if realword else "typo-real", s, t, i, "github")
    priv.write(EVAL_PRIV / "web_en.tsv", HEADER_PRIV)
    return 0


if __name__ == "__main__":
    sys.exit(main())
