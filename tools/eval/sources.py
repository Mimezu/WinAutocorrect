"""Parsers for the downloaded error corpora in data/eval-src/ (untrusted data, read-only)."""
from __future__ import annotations

import csv
import gzip
import json
import os
import re
from pathlib import Path

from evalcommon import EVAL_SRC, LETTERS_RE, boundary_after, clean_field, context_before, dl_distance, nfc, tokens_with_spans

Pair = tuple[str, str]  # (wrong, right)

NL_EXT = {".md", ".markdown", ".mdown", ".mkd", ".txt", ".rst", ".adoc", ".asciidoc", ".tex", ".org",
          ".pod", ".rdoc", ".textile", ".wiki", ".po", ".pot"}
NL_BASENAMES = ("README", "CHANGELOG", "CHANGES", "CONTRIBUTING", "LICENSE", "NEWS", "AUTHORS", "TODO", "HISTORY", "NOTICE")
CODEISH_RE = re.compile(r"[{}<>=;\\`$|]|\(\)|\[\]|://|__|[A-Za-z]\.[A-Za-z]+\(|\b0x")


def _okpair(w: str, r: str, maxdist: int = 2) -> bool:
    if not (LETTERS_RE.match(w) and LETTERS_RE.match(r)):
        return False
    if len(r) < 2 or len(w) < 2 or w == r:
        return False
    return dl_distance(w, r, cap=maxdist) <= maxdist


def wikipedia_lcm() -> list[Pair]:
    p = EVAL_SRC / "wikipedia-lcm" / "for_machines.wiki.txt"
    out = []
    with open(p, encoding="utf-8", errors="replace") as fh:
        for line in fh:
            line = line.strip()
            if "->" not in line:
                continue
            w, r = line.split("->", 1)
            w, r = nfc(w.strip()), nfc(r.strip())
            if "," in r or " " in r or " " in w:  # ambiguous or multi-word
                continue
            if _okpair(w, r):
                out.append((w, r))
    return out


def norvig() -> list[Pair]:
    """Peter Norvig's spell-testset1/2 ("right: wrong wrong …")."""
    out = []
    for n in (1, 2):
        p = EVAL_SRC / "norvig" / f"spell-testset{n}.txt"
        if not p.exists():
            continue
        with open(p, encoding="utf-8", errors="replace") as fh:
            for line in fh:
                if ":" not in line:
                    continue
                r, ws = line.split(":", 1)
                r = r.strip()
                for w in ws.split():
                    if _okpair(w, r):
                        out.append((w, r))
    return out


def birkbeck(files=("aspell.dat", "wikipedia.dat", "missp.dat")) -> dict[str, list[Pair]]:
    """Roger Mitton's corpora: lines `$right` followed by misspellings (`_` = space; skipped)."""
    out: dict[str, list[Pair]] = {}
    for name in files:
        p = EVAL_SRC / "birkbeck" / name
        if not p.exists():
            continue
        pairs = []
        right = None
        with open(p, encoding="latin-1") as fh:
            for line in fh:
                line = line.strip()
                if not line:
                    continue
                if line.startswith("$"):
                    right = line[1:].strip()
                    continue
                w = line.split()[0]
                if right and right != "?" and "_" not in w and _okpair(w, right):
                    pairs.append((nfc(w), nfc(right)))
        out[name] = pairs
    return out


def wicopaco() -> list[Pair]:
    p = EVAL_SRC / "wicopaco" / "df_wicopaco.csv"
    out = []
    with open(p, encoding="utf-8", errors="replace", newline="") as fh:
        rd = csv.DictReader(fh)
        for row in rd:
            w, r = nfc((row.get("error") or "").strip()), nfc((row.get("correction") or "").strip())
            if _okpair(w, r):
                out.append((w, r))
    return out


def _is_natural_language_path(path: str) -> bool:
    ext = os.path.splitext(path)[1].lower()
    base = os.path.basename(path).upper()
    return ext in NL_EXT or base.startswith(NL_BASENAMES)


def github_typo_corpus(lang: str, lexicon=None, allow_realword: bool = True) -> list[dict]:
    """Single-token edits (distance <= 2) from natural-language files, with the line as context.

    lang: 'eng' or 'fra'. Returns dicts: context_before, typed, expected, boundary, realword, path.
    """
    p = EVAL_SRC / "github-typo-corpus" / "github-typo-corpus.v1.0.0.jsonl.gz"
    out = []
    with gzip.open(p, "rt", encoding="utf-8", errors="replace") as fh:
        for line in fh:
            d = json.loads(line)
            for e in d.get("edits", []):
                src, tgt = e.get("src", {}), e.get("tgt", {})
                if src.get("lang") != lang:
                    continue
                if lang == "eng" and not e.get("is_typo"):
                    continue
                path = src.get("path", "")
                if not _is_natural_language_path(path):
                    continue
                s, t = nfc(src.get("text", "")), nfc(tgt.get("text", ""))
                if "\t" in s or len(s) > 400 or CODEISH_RE.search(s):
                    continue
                st = list(tokens_with_spans(s))
                tt = list(tokens_with_spans(t))
                if len(st) != len(tt) or len(st) < 3:
                    continue
                diff = [i for i, (a, b) in enumerate(zip(st, tt)) if a[0] != b[0]]
                if len(diff) != 1:
                    continue
                i = diff[0]
                w, r = st[i][0], tt[i][0]
                # the rest of the line must be identical apart from this token
                if s[: st[i][1]] != t[: tt[i][1]] or s[st[i][2] :] != t[tt[i][2] :]:
                    continue
                if not _okpair(w, r):
                    continue
                if w.lower() == r.lower():  # casing-only edits are not typos for this set
                    continue
                realword = bool(lexicon and lexicon.is_strict_word(w, "en" if lang == "eng" else "fr"))
                if realword and not allow_realword:
                    continue
                out.append({
                    "context_before": context_before(s, st[i][1]),
                    "typed": w,
                    "expected": r,
                    "boundary": boundary_after(s, st[i][2]),
                    "realword": realword,
                    "path": path,
                })
    return out
