"""Build data/build/lexicon.tsv (M1 data contract).

English: SCOWL size 70 via the en_US-large / en_GB-large / en_CA-large
Hunspell dictionaries (official en-wl release), unmunched here.
French:  Grammalecte "toutes variantes" Hunspell dictionary, unmunched here.
Frequencies: wordfreq (large lists) per million; Lexique 3.83 fills in French
forms wordfreq does not know.
Flags: proper, abbr, fr_lower, us/gb/ca.
"""

from __future__ import annotations

import csv
import os
import re
import sys
from collections import defaultdict
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # for `python -I`
from common import (BUILD, GRAMMALECTE_DIR, LEXIQUE_TSV, SCOWL_DIR, Timer, fmt_fpm, log, nfc,  # noqa: E402
                    write_tsv)
from hunspell_unmunch import Rule, load_aff, parse_dic, expand_entry  # noqa: E402
import fr_lower_list  # noqa: E402

FLAG_ORDER = ["proper", "abbr", "fr_lower", "us", "gb", "ca", "nosuggest"]

# Dot-less abbreviations the dictionaries list as ordinary (often capitalised)
# words. Casing cannot tell them apart from proper nouns, so a hand list.
ABBR_EN = set("""Mr Mrs Ms Dr Prof St Mt Jr Sr Rev Lt Sgt Capt Cpl Maj Ave Blvd Rd Inc Ltd Corp Dept Univ
Jan Feb Apr Jun Jul Aug Sep Sept Oct Nov Dec Mon Tue Tues Wed Thu Thur Thurs Fri Sat
etc vs cf approx misc govt dept vol chap""".split())
ABBR_FR = set("""M MM Mme Mmes Mlle Mlles Mgr Dr Pr St Ste Sts Stes Bd Av Cie Sté Éts env etc cf
chap vol éd réf tél déc nov oct janv févr juil vs ibid""".split())

# French elision clitics: the n-gram tokeniser emits them as their own tokens
# ("l'", "école"), so the lexicon knows them too. Hunspell has them as prefixes.
FR_ELISIONS = ["l'", "d'", "j'", "m'", "t'", "s'", "n'", "c'", "ç'", "qu'", "jusqu'", "lorsqu'", "puisqu'", "quoiqu'"]

_LETTERS = re.compile(r"^[^\W\d_]+(?:['’\-][^\W\d_]+)*$")   # letters, inner ' or -
_HAS_DIGIT = re.compile(r"\d")


def is_wordlike(form: str) -> bool:
    """Keep forms made of letters with optional inner apostrophes / hyphens."""
    if not form or _HAS_DIGIT.search(form):
        return False
    return bool(_LETTERS.match(form))


def stem_kind(stem: str) -> str | None:
    """'proper' for Capitalised stems, 'abbr' for ALL-CAPS sigles, else None."""
    letters = [c for c in stem if c.isalpha()]
    if not letters:
        return None
    if all(c.isupper() for c in letters):
        return "abbr" if len(letters) >= 2 else None
    first_alpha = next((i for i, c in enumerate(stem) if c.isalpha()), None)
    if first_alpha is not None and stem[first_alpha].isupper():
        # Paris, McDonald, Saint-Étienne, O'Brien
        return "proper"
    return None


# ----------------------------------------------------------------------------
# English (SCOWL 70 via Hunspell en_*-large)
# ----------------------------------------------------------------------------

def build_english() -> tuple[dict[str, dict], dict]:
    """Return {form: {"variants": set, "kinds": set}} and stats."""
    stats: dict = {}
    out: dict[str, dict] = defaultdict(lambda: {"variants": set(), "kinds": set()})
    for variant, sub in (("us", "en_US-large"), ("gb", "en_GB-large"), ("ca", "en_CA-large")):
        aff_path = SCOWL_DIR / sub / f"{sub}.aff"
        dic_path = SCOWL_DIR / sub / f"{sub}.dic"
        aff = load_aff(aff_path)
        n_stems = n_forms = 0
        nosuggest_stems = 0
        for entry in parse_dic(dic_path, aff):
            if _HAS_DIGIT.search(entry.stem):
                continue
            nosuggest = bool(aff.nosuggest and aff.nosuggest in entry.flags)
            if nosuggest:
                nosuggest_stems += 1
            n_stems += 1
            kind = stem_kind(entry.stem)
            for form in expand_entry(entry, aff):
                form = nfc(form.replace("’", "'"))
                if not is_wordlike(form):
                    continue
                rec = out[form]
                rec["variants"].add(variant)
                if kind:
                    rec["kinds"].add(kind)
                if nosuggest:
                    rec["kinds"].add("nosuggest")
                n_forms += 1
        stats[variant] = {"stems": n_stems, "forms": n_forms, "nosuggest_stems": nosuggest_stems,
                          "skipped_rules": aff.skipped_rules}
        log(f"  en {variant}: {n_stems} stems -> {n_forms} forms")
    # the project's own additions (data/words/extra_en.txt): words SCOWL lacks
    extra = BUILD.parent / "words" / "extra_en.txt"
    n_extra = 0
    if extra.exists():
        for line in extra.read_text(encoding="utf-8").splitlines():
            form = nfc(line.strip())
            if form and not form.startswith("#") and form not in out:
                out[form]["variants"].update(("us", "gb", "ca"))
                kind = stem_kind(form)
                if kind:
                    out[form]["kinds"].add(kind)
                n_extra += 1
    stats["extra"] = n_extra
    log(f"  en extra: {n_extra} forms from {extra.name}")
    stats["forms_total"] = len(out)
    return out, stats


# ----------------------------------------------------------------------------
# French (Grammalecte toutes variantes)
# ----------------------------------------------------------------------------

def _skip_fr_prefix(rule: Rule) -> bool:
    # Elision prefixes (l', d', qu', jusqu', n', ...) produce "l'école" style
    # forms; the tokeniser splits those, so the lexicon keeps the bare word.
    return "'" in rule.add or "’" in rule.add


def _skip_fr_suffix(rule: Rule) -> bool:
    # Clitic suffixes (-je, -tu, -t-il, ...) are hyphen-attached; the engine
    # treats the hyphen as a word boundary, so these forms are never looked up.
    return "-" in rule.add


def build_french() -> tuple[dict[str, dict], dict]:
    aff_path = GRAMMALECTE_DIR / "fr-toutesvariantes.aff"
    dic_path = GRAMMALECTE_DIR / "fr-toutesvariantes.dic"
    aff = load_aff(aff_path)
    out: dict[str, dict] = defaultdict(lambda: {"kinds": set()})
    n_stems = n_forms = 0
    nosuggest_stems = 0
    for entry in parse_dic(dic_path, aff):
        if _HAS_DIGIT.search(entry.stem):
            continue
        nosuggest = bool(aff.nosuggest and aff.nosuggest in entry.flags)
        if nosuggest:
            nosuggest_stems += 1
        n_stems += 1
        kind = stem_kind(entry.stem)
        for form in expand_entry(entry, aff, _skip_fr_prefix, _skip_fr_suffix):
            form = nfc(form.replace("’", "'"))
            if not is_wordlike(form):
                continue
            rec = out[form]
            if kind:
                rec["kinds"].add(kind)
            if nosuggest:
                rec["kinds"].add("nosuggest")
            n_forms += 1
    stats = {"stems": n_stems, "forms_generated": n_forms, "forms_total": len(out),
             "nosuggest_stems": nosuggest_stems, "skipped_rules": aff.skipped_rules}
    log(f"  fr: {n_stems} stems -> {len(out)} distinct forms")
    return out, stats


# ----------------------------------------------------------------------------
# Frequencies
# ----------------------------------------------------------------------------

def wordfreq_table(lang: str) -> dict[str, float]:
    import wordfreq
    d = wordfreq.get_frequency_dict(lang, wordlist="large")
    return {nfc(w): f * 1e6 for w, f in d.items()}


def lexique_tables() -> tuple[dict[str, float], dict[str, set[str]], dict[str, set[str]]]:
    """fpm per ortho (films + books averaged over homographs), and
    lemma -> forms for ADJ / NOM rows (used for fr_lower)."""
    fpm: dict[str, float] = defaultdict(float)
    films: dict[str, float] = defaultdict(float)
    livres: dict[str, float] = defaultdict(float)
    by_lemma_adj: dict[str, set[str]] = defaultdict(set)
    by_lemma_nom: dict[str, set[str]] = defaultdict(set)
    with open(LEXIQUE_TSV, encoding="utf-8", newline="") as f:
        reader = csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE)
        for row in reader:
            ortho = nfc(row["ortho"].strip())
            if not ortho or " " in ortho:
                continue
            try:
                films[ortho] += float(row["freqfilms2"] or 0)
                livres[ortho] += float(row["freqlivres"] or 0)
            except ValueError:
                pass
            cg = row["cgram"]
            lemme = nfc(row["lemme"].strip())
            if cg.startswith("ADJ"):
                by_lemma_adj[lemme].add(ortho)
            elif cg.startswith("NOM"):
                by_lemma_nom[lemme].add(ortho)
    for w in set(films) | set(livres):
        fpm[w] = (films[w] + livres[w]) / 2.0
    return fpm, by_lemma_adj, by_lemma_nom


def fr_lower_forms(fr_forms: set[str], by_lemma_adj, by_lemma_nom) -> tuple[set[str], dict]:
    flagged: set[str] = set()
    missing_lemmas: list[str] = []
    for lemma in fr_lower_list.lemmas():
        cands = set(by_lemma_adj.get(lemma, ())) | set(by_lemma_nom.get(lemma, ()))
        if not cands:
            missing_lemmas.append(lemma)
        cands |= fr_lower_list.regular_inflections(lemma)
        for c in cands:
            if c in fr_forms and c == c.lower():
                flagged.add(c)
    return flagged, {"flagged_forms": len(flagged), "lemmas": len(fr_lower_list.lemmas()),
                     "lemmas_not_in_lexique": missing_lemmas}


# ----------------------------------------------------------------------------
# Assemble
# ----------------------------------------------------------------------------

def coverage(lexicon_lower: set[str], lang: str, n: int = 50000) -> dict:
    import wordfreq
    top = wordfreq.top_n_list(lang, n, wordlist="large")
    alpha = [w for w in top if _LETTERS.match(w)]
    missing = [w for w in top if w.replace("’", "'") not in lexicon_lower]
    missing_alpha = [w for w in alpha if w.replace("’", "'") not in lexicon_lower]
    return {
        "top_n": len(top),
        "missing": len(missing),
        "missing_share": len(missing) / max(1, len(top)),
        "alpha_n": len(alpha),
        "missing_alpha": len(missing_alpha),
        "missing_alpha_share": len(missing_alpha) / max(1, len(alpha)),
        "missing_examples": missing_alpha[:60],
    }


def build(out_path: Path = BUILD / "lexicon.tsv") -> dict:
    report: dict = {}
    with Timer("EN unmunch"):
        en, en_stats = build_english()
    with Timer("FR unmunch"):
        fr, fr_stats = build_french()
    with Timer("wordfreq tables"):
        wf_en = wordfreq_table("en")
        wf_fr = wordfreq_table("fr")
    with Timer("Lexique"):
        lex_fpm, by_adj, by_nom = lexique_tables()
    fr_forms = set(fr)
    flagged, fl_stats = fr_lower_forms(fr_forms, by_adj, by_nom)

    rows: list[tuple[str, str, str, str]] = []
    en_fpm_known = fr_fpm_known = fr_from_lexique = 0

    def freq_lookup(table: dict[str, float], form: str) -> float:
        v = table.get(form)
        if v is None and form != form.lower():
            v = table.get(form.lower())
        return v or 0.0

    for form in sorted(en):
        rec = en[form]
        flags = []
        kinds = set(rec["kinds"])
        if form in ABBR_EN:
            kinds = {"abbr"} | (kinds & {"nosuggest"})
        if "proper" in kinds:
            flags.append("proper")
        if "abbr" in kinds:
            flags.append("abbr")
        variants = rec["variants"]
        if variants != {"us", "gb", "ca"}:
            flags.extend(v for v in ("us", "gb", "ca") if v in variants)
        if "nosuggest" in kinds:
            flags.append("nosuggest")
        f = freq_lookup(wf_en, form)
        if f > 0:
            en_fpm_known += 1
        rows.append((form, "en", fmt_fpm(f), ",".join(flags)))

    for el in FR_ELISIONS:
        fr.setdefault(el, {"kinds": set()})
    for form in sorted(fr):
        rec = fr[form]
        flags = []
        kinds = set(rec["kinds"])
        if form in ABBR_FR:
            kinds = {"abbr"} | (kinds & {"nosuggest"})
        if "proper" in kinds:
            flags.append("proper")
        if "abbr" in kinds:
            flags.append("abbr")
        if form in flagged:
            flags.append("fr_lower")
        if "nosuggest" in kinds:
            flags.append("nosuggest")
        if len(form) == 1:
            # wordfreq strips the apostrophe of elisions, so its "l" is really
            # "l'" (18,000 fpm). Single letters take Lexique's value instead.
            f = freq_lookup(lex_fpm, form)
            if f > 0:
                fr_from_lexique += 1
        elif form in FR_ELISIONS:
            # Lexique knows l', d', j', ... ; for the rest use wordfreq's
            # apostrophe-stripped token ("qu" is what wordfreq counts for qu').
            f = freq_lookup(lex_fpm, form)
            if f > 0:
                fr_from_lexique += 1
            else:
                f = freq_lookup(wf_fr, form[:-1])
        else:
            f = freq_lookup(wf_fr, form)
            if f <= 0:
                f = freq_lookup(lex_fpm, form)
                if f > 0:
                    fr_from_lexique += 1
        if f > 0:
            fr_fpm_known += 1
        rows.append((form, "fr", fmt_fpm(f), ",".join(flags)))

    # Order: language, then form (binary code point order: deterministic).
    rows.sort(key=lambda r: (r[1], r[0]))
    n = write_tsv(out_path, ["form", "lang", "fpm", "flags"], rows)

    en_lower = {f.lower() for f in en}
    fr_lower_set = {f.lower() for f in fr}
    with Timer("coverage check"):
        cov_en = coverage(en_lower, "en")
        cov_fr = coverage(fr_lower_set, "fr")

    def count_flag(lang: str, flag: str) -> int:
        return sum(1 for r in rows if r[1] == lang and flag in r[3].split(","))

    both = len(en_lower & fr_lower_set)
    report.update({
        "rows": n,
        "en": {**en_stats, "rows": len(en), "fpm_known": en_fpm_known,
               "proper": count_flag("en", "proper"), "abbr": count_flag("en", "abbr"),
               "nosuggest": count_flag("en", "nosuggest"),
               "us": count_flag("en", "us"), "gb": count_flag("en", "gb"), "ca": count_flag("en", "ca"),
               "no_variant_flag": sum(1 for r in rows if r[1] == "en" and not any(v in r[3].split(",") for v in ("us", "gb", "ca")))},
        "fr": {**fr_stats, "rows": len(fr), "fpm_known": fr_fpm_known, "fpm_from_lexique": fr_from_lexique,
               "proper": count_flag("fr", "proper"), "abbr": count_flag("fr", "abbr"),
               "nosuggest": count_flag("fr", "nosuggest"),
               "fr_lower": count_flag("fr", "fr_lower"), "fr_lower_detail": fl_stats},
        "forms_in_both_languages_ci": both,
        "coverage_en_top50k": cov_en,
        "coverage_fr_top50k": cov_fr,
    })
    return report


if __name__ == "__main__":
    import json
    from common import lower_priority
    lower_priority()
    rep = build()
    json.dump(rep, sys.stdout, indent=1, ensure_ascii=False)
