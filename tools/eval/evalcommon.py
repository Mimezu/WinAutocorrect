"""Shared helpers for the M1 evaluation test-set builder.

Everything here follows docs/M1-DATA-CONTRACT.md: UTF-8, NFC, tab-separated,
header line, no quoting, fields never contain tabs or newlines.
"""
from __future__ import annotations

import os
import re
import sys
import unicodedata
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DATA = ROOT / "data"
RAW = DATA / "raw"
BUILD = DATA / "build"
EVAL_SRC = DATA / "eval-src"
EVAL_PUB = DATA / "eval"
EVAL_PRIV = DATA / "eval-private"
CACHE = EVAL_SRC / "_cache"
GEN = Path(__file__).resolve().parent / "generated"

HEADER = ["id", "context_before", "typed", "expected", "tags"]
TAG_ORDER = ["lang", "kind", "first", "window", "boundary", "layout", "src"]
LANGS = {"en", "fr", "mix"}
KINDS = {"typo", "accent", "caps", "name", "clean", "realword"}
LAYOUTS = {"us-intl", "azerty"}

# A word: letters (any script), optional inner apostrophes/hyphens. No digits, no underscore.
WORD_RE = re.compile(r"[^\W\d_]+(?:['’][^\W\d_]+)*(?:-[^\W\d_]+(?:['’][^\W\d_]+)*)*")
LETTERS_RE = re.compile(r"^[^\W\d_]+$")


def set_low_priority() -> None:
    """Run at idle priority so the build never competes with the user's game."""
    if sys.platform != "win32":
        try:
            os.nice(19)
        except Exception:
            pass
        return
    try:
        import ctypes

        k32 = ctypes.windll.kernel32
        IDLE_PRIORITY_CLASS = 0x40
        k32.SetPriorityClass(k32.GetCurrentProcess(), IDLE_PRIORITY_CLASS)
    except Exception:
        pass


def nfc(s: str) -> str:
    return unicodedata.normalize("NFC", s)


def strip_accents(s: str) -> str:
    """école -> ecole, ça -> ca. Keeps œ/æ (they are not accents)."""
    out = []
    for ch in unicodedata.normalize("NFD", s):
        if unicodedata.category(ch) == "Mn":
            continue
        out.append(ch)
    return unicodedata.normalize("NFC", "".join(out))


def has_accent(s: str) -> bool:
    return strip_accents(s) != s


def dl_distance(a: str, b: str, cap: int = 3) -> int:
    """Damerau-Levenshtein (optimal string alignment) distance, capped."""
    if a == b:
        return 0
    la, lb = len(a), len(b)
    if abs(la - lb) > cap:
        return cap + 1
    prev2 = None
    prev = list(range(lb + 1))
    for i in range(1, la + 1):
        cur = [i] + [0] * lb
        ca = a[i - 1]
        for j in range(1, lb + 1):
            cost = 0 if ca == b[j - 1] else 1
            v = min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + cost)
            if prev2 is not None and i > 1 and j > 1 and ca == b[j - 2] and a[i - 2] == b[j - 1]:
                v = min(v, prev2[j - 2] + 1)
            cur[j] = v
        prev2, prev = prev, cur
        if min(prev) > cap:
            return cap + 1
    return prev[lb]


_WS_RE = re.compile(r"\s+")


def clean_field(s: str, max_len: int = 200) -> str:
    """Make a string safe for a TSV field: NFC, no tabs/newlines/odd spaces, trimmed.

    Long contexts are cut from the left at a word boundary.
    """
    s = nfc(s).replace(" ", " ").replace(" ", " ").replace(" ", " ")
    s = _WS_RE.sub(" ", s).strip()
    if len(s) > max_len:
        s = s[-max_len:]
        sp = s.find(" ")
        if 0 <= sp < 40:
            s = s[sp + 1 :]
    return s


def tokens_with_spans(text: str):
    """Yield (token, start, end) for every word in text."""
    for m in WORD_RE.finditer(text):
        yield m.group(0), m.start(), m.end()


def boundary_after(text: str, end: int) -> str | None:
    """The tag value for the key that ended the word, or None for the default (space)."""
    if end >= len(text):
        return None
    ch = text[end]
    if ch.isspace():
        return None
    if ch in "\t|;=":  # would break the tag syntax
        return None
    return ch


def context_before(text: str, start: int) -> str:
    return clean_field(text[:start])


@dataclass
class Row:
    id: str
    context_before: str
    typed: str
    expected: str
    lang: str
    kind: str
    first: bool = False
    window: list[str] = field(default_factory=list)
    boundary: str | None = None
    layout: str | None = None
    src: str | None = None

    def tags(self) -> str:
        parts = [f"lang={self.lang}", f"kind={self.kind}"]
        if self.first:
            parts.append("first=yes")
        if self.window:
            parts.append("window=" + "|".join(self.window))
        if self.boundary is not None:
            parts.append(f"boundary={self.boundary}")
        if self.layout:
            parts.append(f"layout={self.layout}")
        if self.src:
            parts.append(f"src={self.src}")
        return ";".join(parts)

    def line(self) -> str:
        return "\t".join([self.id, self.context_before, self.typed, self.expected, self.tags()])


def number_rows(rows: list[Row], prefix: str) -> list[Row]:
    width = max(4, len(str(len(rows))))
    for i, r in enumerate(rows, 1):
        r.id = f"{prefix}-{i:0{width}d}"
    return rows


def write_tsv(path: Path, rows: list[Row]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("\t".join(HEADER) + "\n")
        for r in rows:
            fh.write(nfc(r.line()) + "\n")


def write_text(path: Path, lines: list[str]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as fh:
        for ln in lines:
            fh.write(nfc(ln.rstrip("\n")) + "\n")


def log(*a) -> None:
    print(*a, file=sys.stderr, flush=True)
