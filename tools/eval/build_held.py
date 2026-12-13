"""Builds the large held-out clean English set of sent-eval's `held` suite.

Every sentence of UD English EWT and GUM that carries no marked typo and no known misspelling,
minus the ones the `web` sets already use: real web, mail, review, forum and essay text, none of
it in the word counts (those come from the Leipzig corpora only). Clean rows only: every change
the app makes to them is a false change. About 25,000 sentences, 400,000 words, so a false-change
rate of 1 in 10,000 words is measured, not guessed.

Private (GUM is CC BY-NC-SA 4.0): data/eval-private/held_en.tsv, never distributed.
Run: python -I tools/eval/build_held.py
"""
from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from build_web import Writer, conllu_sentences, known_misspelling, ok_sentence  # noqa: E402
from evalcommon import EVAL_PRIV, EVAL_PUB, EVAL_SRC, set_low_priority  # noqa: E402
from lexicon import Lexicon  # noqa: E402
from sources import wikipedia_lcm  # noqa: E402

HEADER = """# WinAutocorrect held-out clean English set, PRIVATE (never distributed): UD English EWT
# (CC BY-SA 4.0) and GUM (CC BY-NC-SA 4.0), every sentence without a marked typo, minus those of
# the web sets. Built by tools/eval/build_held.py. Clean rows only.
"""


def used_sentences() -> set[str]:
    out = set()
    for p in (EVAL_PUB / "web_en.tsv", EVAL_PRIV / "web_en.tsv"):
        if p.exists():
            for line in p.read_text(encoding="utf-8").splitlines():
                parts = line.split("\t")
                if len(parts) == 3 and not line.startswith("#"):
                    out.add(parts[1])
                    out.add(parts[2])
    return out


def main() -> int:
    set_low_priority()
    lex = Lexicon()
    wrong_to_right = {}
    for wrong, right in wikipedia_lcm():
        if right.islower() and wrong.islower():
            wrong_to_right.setdefault(wrong, right)
    used = used_sentences()
    w = Writer("held")
    seen = set()
    for src in ("ewt", "gum"):
        for s, typos in conllu_sentences(sorted((EVAL_SRC / f"ud-{src}").glob("*.conllu"))):
            if typos != [] or not ok_sentence(s) or s in used or s in seen:
                continue
            if known_misspelling(s, wrong_to_right, lex) is not None:
                continue
            seen.add(s)
            w.add("clean", s, s, 0, src)
    w.write(EVAL_PRIV / "held_en.tsv", HEADER)
    print(f"{sum(len(s.split()) for s in seen)} words")
    return 0


if __name__ == "__main__":
    sys.exit(main())
