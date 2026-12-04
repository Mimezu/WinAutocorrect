"""M1 data pipeline entry point. Re-runnable.

    tools\\.venv\\Scripts\\python.exe -I tools\\data\\build_all.py [--skip-lexicon] [--skip-ngrams]

Produces data/build/{lexicon.tsv, unigrams_en.tsv, unigrams_fr.tsv,
bigrams_en.tsv, bigrams_fr.tsv, SOURCES.md, build-report.md, build-report.json}
and refreshes data/licenses/*.txt. Runs at below-normal CPU priority.
"""

from __future__ import annotations

import json
import os
import random
import sys
import time
from pathlib import Path

# The pipeline is run with `python -I` (raw data is untrusted), which does not
# put the script directory on sys.path; add it explicitly.
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from common import BUILD, LICENSES, Timer, human_size, log, lower_priority  # noqa: E402


def random_rows(path: Path, n: int = 20, seed: int = 20261203) -> list[str]:
    """Reservoir-sample n data rows (skip header and #total)."""
    rng = random.Random(seed)
    sample: list[str] = []
    seen = 0
    with open(path, encoding="utf-8") as f:
        next(f, None)
        for line in f:
            if line.startswith("#"):
                continue
            seen += 1
            if len(sample) < n:
                sample.append(line.rstrip("\n"))
            else:
                j = rng.randrange(seen)
                if j < n:
                    sample[j] = line.rstrip("\n")
    return sample


def count_rows(path: Path) -> int:
    n = 0
    with open(path, encoding="utf-8") as f:
        next(f, None)
        for line in f:
            if not line.startswith("#"):
                n += 1
    return n


def check_contract(path: Path) -> list[str]:
    """Cheap checks of the contract's file-level rules."""
    import unicodedata
    problems: list[str] = []
    with open(path, "rb") as f:
        data = f.read()
    if b"\r" in data:
        problems.append("contains CR")
    text = data.decode("utf-8")
    if unicodedata.normalize("NFC", text) != text:
        problems.append("not NFC")
    lines = text.split("\n")
    ncols = len(lines[0].split("\t"))
    for i, ln in enumerate(lines[1:], start=2):
        if not ln:
            if i != len(lines):
                problems.append(f"empty line {i}")
            continue
        if ln.startswith("#"):
            continue
        if ln.count("\t") != ncols - 1:
            problems.append(f"line {i}: {ln.count('\t') + 1} columns")
            if len(problems) > 5:
                break
        if '"' in ln and path.name.startswith(("unigrams", "bigrams")) is False and ln.split("\t")[0].startswith('"'):
            problems.append(f"line {i}: quoted field")
    return problems


def main(argv: list[str]) -> int:
    lower_priority()
    t0 = time.time()
    BUILD.mkdir(parents=True, exist_ok=True)
    report: dict = {"started": time.strftime("%Y-%m-%d %H:%M:%S")}

    if "--skip-lexicon" not in argv:
        import build_lexicon
        with Timer("lexicon"):
            report["lexicon"] = build_lexicon.build()
    if "--skip-ngrams" not in argv:
        import build_ngrams
        with Timer("ngrams"):
            report["ngrams"] = build_ngrams.build()

    import sources
    with Timer("SOURCES.md + licenses"):
        sources.write_license_files()
        sources.write_sources_md()

    files = ["lexicon.tsv", "unigrams_en.tsv", "unigrams_fr.tsv", "bigrams_en.tsv", "bigrams_fr.tsv"]
    report["files"] = {}
    for name in files:
        p = BUILD / name
        if not p.exists():
            report["files"][name] = {"missing": True}
            continue
        report["files"][name] = {
            "bytes": p.stat().st_size,
            "size": human_size(p.stat().st_size),
            "rows": count_rows(p),
            "problems": check_contract(p),
            "sample": random_rows(p),
        }
    report["elapsed_s"] = round(time.time() - t0, 1)

    (BUILD / "build-report.json").write_text(json.dumps(report, indent=1, ensure_ascii=False), encoding="utf-8", newline="\n")
    write_report_md(report, BUILD / "build-report.md")
    log(f"all done in {report['elapsed_s']}s")
    return 0


def write_report_md(rep: dict, path: Path) -> None:
    L: list[str] = ["# Build report", "", f"Started {rep['started']}, took {rep['elapsed_s']} s.", ""]
    L += ["## Files", "", "| File | Size | Rows | Contract checks |", "|---|---|---|---|"]
    for name, info in rep["files"].items():
        if info.get("missing"):
            L.append(f"| {name} | missing | | |")
        else:
            L.append(f"| {name} | {info['size']} ({info['bytes']:,} B) | {info['rows']:,} | {'ok' if not info['problems'] else '; '.join(info['problems'])} |")
    L.append("")
    if "lexicon" in rep:
        lx = rep["lexicon"]
        L += ["## Lexicon", "", f"- rows: {lx['rows']:,}"]
        en, fr = lx["en"], lx["fr"]
        L += [f"- en: {en['rows']:,} forms (stems us {en['us'] and en.get('us')}", ]
        L[-1] = (f"- en: {en['rows']:,} forms from {en['us'] if False else ''}".rstrip())
        L[-1] = (f"- en: {en['rows']:,} forms; stems per list: us {en['us'] if False else ''}").rstrip()
        L.pop()
        L.append(f"- en: {en['rows']:,} forms (stems: us {en['us_stems'] if 'us_stems' in en else en.get('us', '')})")
        L.pop()
        L.append(f"- en: {en['rows']:,} forms; fpm known for {en['fpm_known']:,}; proper {en['proper']:,}; abbr {en['abbr']:,}; "
                 f"nosuggest {en['nosuggest']:,}; "
                 f"variant flags us {en['us']:,} / gb {en['gb']:,} / ca {en['ca']:,}; in all three lists (no flag) {en['no_variant_flag']:,}")
        for v in ("us", "gb", "ca"):
            st = en[v]
            if isinstance(st, dict):
                L.append(f"  - {v}: {st['stems']:,} stems -> {st['forms']:,} forms (NOSUGGEST stems {st['nosuggest_stems']})")
        L.append(f"- fr: {fr['rows']:,} forms from {fr['stems']:,} stems; fpm known for {fr['fpm_known']:,} "
                 f"({fr['fpm_from_lexique']:,} from Lexique); proper {fr['proper']:,}; abbr {fr['abbr']:,}; fr_lower {fr['fr_lower']:,}; "
                 f"nosuggest {fr['nosuggest']:,} forms from {fr['nosuggest_stems']} NOSUGGEST stems")
        fl = fr["fr_lower_detail"]
        L.append(f"  - fr_lower: {fl['lemmas']} hand lemmas, {fl['flagged_forms']} forms flagged; lemmas unknown to Lexique: {', '.join(fl['lemmas_not_in_lexique']) or 'none'}")
        L.append(f"- forms present in both languages (case-insensitive): {lx['forms_in_both_languages_ci']:,}")
        for lang in ("en", "fr"):
            c = lx[f"coverage_{lang}_top50k"]
            L.append(f"- wordfreq top-{c['top_n']:,} {lang}: {c['missing']:,} missing ({c['missing_share']:.1%}); "
                     f"letters-only tokens {c['alpha_n']:,}: {c['missing_alpha']:,} missing ({c['missing_alpha_share']:.1%}). "
                     f"Examples: {' '.join(c['missing_examples'][:40])}")
        L.append("")
    if "ngrams" in rep:
        L += ["## N-grams", ""]
        for lang, ng in rep["ngrams"].items():
            L.append(f"- {lang}: {ng['sentences']:,} sentences, {ng['tokens_total']:,} tokens (incl. <s>); "
                     f"{ng['unigram_types']:,} unigram types -> {ng['unigram_rows']:,} rows (count>=2); "
                     f"{ng['bigram_types']:,} bigram types -> {ng['bigram_rows']:,} rows (count>=2) covering "
                     f"{ng['bigram_tokens_covered'] / max(1, ng['bigram_tokens_all']):.1%} of bigram tokens; <num> tokens {ng['num_token_count']:,}")
            L.append("  - top unigrams: " + ", ".join(f"{w} {c:,}" for w, c in ng["top_unigrams"]))
        L.append("")
    L += ["## 20 random rows per file", ""]
    for name, info in rep["files"].items():
        if info.get("missing"):
            continue
        L += [f"### {name}", "", "```"] + info["sample"] + ["```", ""]
    path.write_text("\n".join(L) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
