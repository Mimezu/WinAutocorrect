"""Build the M1 evaluation test sets (docs/M1-DATA-CONTRACT.md).

    py -I tools/eval/build_sets.py [--only typos_en,typos_fr,caps,mixed,names,clean]
                                   [--seed N] [--refresh-llm] [--offline] [--no-validate]

Reads data/eval-src/ (downloads), data/raw/ (the pipeline's downloads, read-only) and, for the
private names set, the user's WoW Forever files (read-only, local). Writes data/eval/ (shareable)
and data/eval-private/ (non-commercial, unclear or personal). Re-runnable; all randomness is seeded;
LLM output is cached under tools/eval/generated/ so a rebuild needs no server (--offline).
"""
from __future__ import annotations

import argparse
import random
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from evalcommon import EVAL_PRIV, EVAL_PUB, log, number_rows, set_low_priority, write_text, write_tsv  # noqa: E402

ALL = ["typos_en", "typos_fr", "caps", "mixed", "accent_cross", "names", "clean"]


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--only", default=",".join(ALL))
    ap.add_argument("--seed", type=int, default=20261203)
    ap.add_argument("--refresh-llm", action="store_true", help="ignore cached BridgeControl answers")
    ap.add_argument("--offline", action="store_true", help="never call BridgeControl; use the cache only")
    ap.add_argument("--no-validate", action="store_true")
    ap.add_argument("--normal-priority", action="store_true")
    a = ap.parse_args()
    if not a.normal_priority:
        set_low_priority()
    only = set(a.only.split(","))
    t0 = time.time()

    from lexicon import Lexicon
    from sentences import Sentences

    lex = Lexicon()
    sents = Sentences(lex, a.seed)
    written: list[Path] = []

    def out(path: Path, rows, prefix):
        write_tsv(path, number_rows(rows, prefix))
        written.append(path)
        log(f"  wrote {path.relative_to(EVAL_PUB.parent.parent)}: {len(rows)} rows")

    if "typos_en" in only:
        import set_typos_en
        pub, priv = set_typos_en.build(lex, sents, random.Random(a.seed + 1))
        out(EVAL_PUB / "typos_en.tsv", pub, "en")
        out(EVAL_PRIV / "typos_en.tsv", priv, "enp")
    if "typos_fr" in only:
        import set_typos_fr
        pub, priv = set_typos_fr.build(lex, sents, random.Random(a.seed + 2))
        out(EVAL_PUB / "typos_fr.tsv", pub, "fr")
        out(EVAL_PRIV / "typos_fr.tsv", priv, "frp")
    if "caps" in only:
        import set_caps
        out(EVAL_PUB / "caps.tsv", set_caps.build(lex, sents, random.Random(a.seed + 3)), "cp")
    if "mixed" in only:
        import set_mixed
        rows, clean = set_mixed.build(lex, random.Random(a.seed + 4), refresh=a.refresh_llm, offline=a.offline)
        out(EVAL_PUB / "mixed.tsv", rows, "mx")
        write_text(EVAL_PUB / "clean_mixed.txt", clean)
        written.append(EVAL_PUB / "clean_mixed.txt")
    if "accent_cross" in only:  # after "mixed": it mines clean_mixed.txt
        import set_accent_cross
        out(EVAL_PUB / "accent_cross.tsv", set_accent_cross.build(lex, sents, random.Random(a.seed + 8)), "ac")
    if "names" in only:
        import set_names
        out(EVAL_PUB / "names.tsv", set_names.build_public(lex, random.Random(a.seed + 5), refresh=a.refresh_llm, offline=a.offline), "nm")
        out(EVAL_PRIV / "names.tsv", set_names.build_private(lex, random.Random(a.seed + 6)), "nmp")
    if "clean" in only:
        import set_clean
        texts = set_clean.build(sents, random.Random(a.seed + 7))
        for lang, lines in texts.items():
            p = EVAL_PUB / f"clean_{lang}.txt"
            write_text(p, lines)
            written.append(p)
        set_clean.write_placeholder()

    log(f"done in {time.time() - t0:.0f}s")
    if not a.no_validate:
        import validate
        return validate.main([str(p) for p in written])
    return 0


if __name__ == "__main__":
    sys.exit(main())
