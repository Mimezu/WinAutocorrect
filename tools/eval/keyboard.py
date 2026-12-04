"""Keyboard geometries and a seeded typo generator.

Two layouts: US / US-International QWERTY (`us-intl`) and French AZERTY (`azerty`).
Neighbour keys are computed from the physical row stagger, so the model is the same
one the engine will use for its keyboard edit costs (02 §1.3). Only neighbours that
produce a letter are used, so a generated typo never contains a digit or symbol
(those are hard-gated by the engine and would make the row pointless).
"""
from __future__ import annotations

import math
import random

# Rows as typed without Shift. x offset of each row in key units.
LAYOUTS = {
    "us-intl": [
        (0.0, "`1234567890-="),
        (1.5, "qwertyuiop[]\\"),
        (1.75, "asdfghjkl;'"),
        (2.25, "zxcvbnm,./"),
    ],
    "azerty": [
        (0.0, "²&é\"'(-è_çà)="),
        (1.5, "azertyuiop^$"),
        (1.75, "qsdfghjklmù*"),
        (2.25, "<wxcvbn,;:!"),
    ],
}


def _positions(layout: str) -> dict[str, tuple[float, float]]:
    pos = {}
    for y, (x0, row) in enumerate(LAYOUTS[layout]):
        for i, ch in enumerate(row):
            pos[ch] = (x0 + i, float(y))
    return pos


_NEIGHBOURS: dict[str, dict[str, list[str]]] = {}


def neighbours(layout: str) -> dict[str, list[str]]:
    """Letter -> adjacent letters (distance <= 1.2 key units)."""
    if layout in _NEIGHBOURS:
        return _NEIGHBOURS[layout]
    pos = _positions(layout)
    out: dict[str, list[str]] = {}
    for a, (ax, ay) in pos.items():
        if not a.isalpha():
            continue
        near = []
        for b, (bx, by) in pos.items():
            if a == b or not b.isalpha():
                continue
            if math.hypot(ax - bx, ay - by) <= 1.2:
                near.append(b)
        out[a] = sorted(near)
    _NEIGHBOURS[layout] = out
    return out


def _match_case(src: str, new: str) -> str:
    return new.upper() if src.isupper() else new


def one_edit(word: str, rng: random.Random, layout: str) -> str | None:
    """Apply one keyboard-plausible edit; return None if nothing applies."""
    nb = neighbours(layout)
    n = len(word)
    ops = ["sub", "sub", "trans", "double", "omit", "insert"]
    rng.shuffle(ops)
    for op in ops:
        if op == "sub":
            idx = [i for i, c in enumerate(word) if c.lower() in nb]
            if not idx:
                continue
            i = rng.choice(idx)
            c = word[i]
            return word[:i] + _match_case(c, rng.choice(nb[c.lower()])) + word[i + 1 :]
        if op == "trans" and n >= 2:
            idx = [i for i in range(n - 1) if word[i] != word[i + 1]]
            if not idx:
                continue
            i = rng.choice(idx)
            return word[:i] + word[i + 1] + word[i] + word[i + 2 :]
        if op == "double":
            i = rng.randrange(n)
            return word[: i + 1] + word[i] + word[i + 1 :]
        if op == "omit" and n >= 3:
            i = rng.randrange(n)
            return word[:i] + word[i + 1 :]
        if op == "insert":
            idx = [i for i, c in enumerate(word) if c.lower() in nb]
            if not idx:
                continue
            i = rng.choice(idx)
            c = word[i]
            ins = _match_case(c, rng.choice(nb[c.lower()]))
            return word[:i] + ins + word[i:] if rng.random() < 0.5 else word[: i + 1] + ins + word[i + 1 :]
    return None


def make_typo(word: str, rng: random.Random, layout: str, is_word, two_edit_share: float = 0.15,
              tries: int = 30) -> str | None:
    """Return a non-word typo of `word` (1 edit, sometimes 2), or None.

    `is_word(s)` must return True for any real EN/FR word (lowercase compare), so the
    result is guaranteed to be a non-word error (v1 has no real-word correction).
    """
    for _ in range(tries):
        n_edits = 2 if rng.random() < two_edit_share and len(word) >= 6 else 1
        t = word
        ok = True
        for _ in range(n_edits):
            t2 = one_edit(t, rng, layout)
            if t2 is None:
                ok = False
                break
            t = t2
        if not ok or t == word or not t.isalpha():
            continue
        if is_word(t.lower()):
            continue
        # never change the case of the first letter (keeps sentence-start rows clean)
        if t[0].isupper() != word[0].isupper():
            continue
        return t
    return None
