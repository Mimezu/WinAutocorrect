"""Source manifest: URLs, versions, licenses. Writes data/build/SOURCES.md and
the per-source attribution files in data/licenses/.

Hashes are computed from the files on disk at build time.
"""

from __future__ import annotations

import importlib.metadata
import shutil
from pathlib import Path

from common import BUILD, LEIPZIG_1M_NAMES, LICENSES, RAW, ROOT, human_size, sha256_file

DOWNLOAD_DATE = "2026-12-03"

SOURCES = [
    {
        "key": "scowl",
        "name": "SCOWL (Spell Checker Oriented Word Lists) size 70, Hunspell en_US-large / en_GB-large / en_CA-large",
        "version": "2026.02.25 (tag rel-2026.02.25, commit 7e99eda)",
        "urls": [
            "https://github.com/en-wl/wordlist/releases/download/rel-2026.02.25/hunspell-en_US-large-2026.02.25.zip",
            "https://github.com/en-wl/wordlist/releases/download/rel-2026.02.25/hunspell-en_GB-large-2026.02.25.zip",
            "https://github.com/en-wl/wordlist/releases/download/rel-2026.02.25/hunspell-en_CA-large-2026.02.25.zip",
        ],
        "files": [
            RAW / "scowl" / "hunspell-en_US-large-2026.02.25.zip",
            RAW / "scowl" / "hunspell-en_GB-large-2026.02.25.zip",
            RAW / "scowl" / "hunspell-en_CA-large-2026.02.25.zip",
        ],
        "license": "SCOWL permissive licence (MIT-like; Kevin Atkinson, 2000-2026) for the word lists; "
                   "affix file BSD-style (Geoff Kuenning). Full text in each README_en_*-large.txt.",
        "license_file": "SCOWL.txt",
        "ship": "Ship (derived forms + attribution)",
        "fed": "lexicon.tsv: English forms, us/gb/ca flags, proper/abbr flags",
        "notes": "The README states the -large dictionaries correspond to SCOWL size 70 "
                 "(mk-list -v1 --accents=both en_US 70). The plain SCOWL tarball of this release "
                 "is not published on GitHub and SourceForge refuses non-browser downloads, "
                 "so the three official Hunspell packages were used instead.",
    },
    {
        "key": "grammalecte",
        "name": "Dictionnaires orthographiques français (Grammalecte / ex-Dicollecte), Hunspell, « Toutes variantes »",
        "version": "7.7 (2025-12-15)",
        "urls": ["https://www.grammalecte.net/dic/hunspell-french-dictionaries-v7.7.zip"],
        "files": [RAW / "grammalecte" / "hunspell-french-dictionaries-v7.7.zip"],
        "license": "MPL-2.0 (Mozilla Public License 2.0), stated in README_dict_fr.txt inside the archive "
                   "(\"Licence : MPL : Mozilla Public License version 2.0\"). Author: Olivier R.",
        "license_file": "Grammalecte-fr-dictionary.txt",
        "ship": "Ship (unmunched forms; keep the MPL notice with the data file)",
        "fed": "lexicon.tsv: French forms, proper/abbr flags",
        "notes": "Confirmed at source: the archive's README names MPL-2.0. The Grammalecte grammar "
                 "checker itself is GPL-3 and is not used.",
    },
    {
        "key": "lexique",
        "name": "Lexique 3.83 (New, Pallier et al.)",
        "version": "3.83 (2019-06-04 files; zip repackaged 2026-11-17)",
        "urls": ["https://www.lexique.org/databases/Lexique383/Lexique383.zip",
                 "https://www.lexique.org/databases/Lexique383/README-Lexique.txt"],
        "files": [RAW / "lexique383" / "Lexique383.zip", RAW / "lexique383" / "README-Lexique.txt"],
        "license": "CC BY-SA 4.0 (README-Lexique.txt and CC.BY.SA.txt inside the zip).",
        "license_file": "Lexique383.txt",
        "ship": "Ship (derived frequencies, credited; keep ShareAlike in mind for the derived table)",
        "fed": "lexicon.tsv: French fpm where wordfreq has none; POS/lemma for fr_lower inflections",
        "notes": "",
    },
    {
        "key": "wordfreq",
        "name": "wordfreq (Robyn Speer), 'large' EN and FR word lists",
        "version": None,  # filled from the installed package
        "urls": ["https://pypi.org/project/wordfreq/", "https://github.com/rspeer/wordfreq"],
        "files": [ROOT / "tools" / ".venv" / "Lib" / "site-packages" / "wordfreq" / "data" / "large_en.msgpack.gz",
                  ROOT / "tools" / ".venv" / "Lib" / "site-packages" / "wordfreq" / "data" / "large_fr.msgpack.gz"],
        "license": "Code Apache-2.0; data files CC BY-SA 4.0 with credits to the underlying corpora "
                   "(Exquisite Corpus, OpenSubtitles/SUBTLEX, Wikipedia, Google Books Ngrams, OSCAR, "
                   "Twitter, Reddit, ...) as listed in the package METADATA.",
        "license_file": "wordfreq.txt",
        "ship": "Ship (derived fpm column, CC BY-SA 4.0, credited)",
        "fed": "lexicon.tsv: fpm for both languages; the top-50k coverage check",
        "notes": "Installed into tools/.venv with pip. Data frozen in 2021 (SUNSET.md), which suits us.",
    },
    {
        "key": "leipzig",
        "name": "Leipzig Corpora Collection: 1M-sentence sets (English news 2024, web 2018, Wikipedia 2016; French news 2023, Canadian web 2020, Wikipedia 2021)",
        "version": "eng_news_2024_1M, eng-com_web-public_2018_1M, eng_wikipedia_2016_1M, fra_news_2023_1M, fra-ca_web_2020_1M, fra_wikipedia_2021_1M (downloaded 2026-12-13); before that eng_news_2024_300K and fra_news_2023_300K",
        "urls": [f"https://downloads.wortschatz-leipzig.de/corpora/{n}.tar.gz" for names in LEIPZIG_1M_NAMES.values() for n in names],
        "files": [RAW / "leipzig1m" / n / f"{n}.tar.gz" for names in LEIPZIG_1M_NAMES.values() for n in names],
        "license": "Terms of usage page (https://wortschatz.uni-leipzig.de/en/usage): corpora downloads "
                   "are CC BY 4.0 per the research note; the page also carries a general CC BY-NC "
                   "statement. NOT re-verified on 2026-12-03: the page is behind a JavaScript bot "
                   "check that cannot be read from a script. Treat as build-only until read.",
        "license_file": "Leipzig-Corpora.txt",
        "ship": "Build-only (derived n-gram counts; attribution kept anyway)",
        "fed": "unigrams_*.tsv, bigrams_*.tsv",
        "notes": "Shuffled single sentences (no document context). Only the -sentences.txt files are used; "
                 "every sentence of the evaluation sets is left out of the counts.",
    },
]


def wordfreq_version() -> str:
    try:
        return importlib.metadata.version("wordfreq")
    except importlib.metadata.PackageNotFoundError:
        return "not installed"


def write_license_files() -> None:
    LICENSES.mkdir(parents=True, exist_ok=True)
    # SCOWL: the README carries the full copyright and permission notice.
    scowl_readme = RAW / "scowl" / "en_US-large" / "README_en_US-large.txt"
    txt = scowl_readme.read_text(encoding="utf-8", errors="replace") if scowl_readme.exists() else ""
    (LICENSES / "SCOWL.txt").write_text(
        "SCOWL (Spell Checker Oriented Word Lists), size 70, via the en_US-large / en_GB-large /\n"
        "en_CA-large Hunspell dictionaries, release 2026.02.25.\n"
        "https://wordlist.aspell.net  -  https://github.com/en-wl/wordlist\n\n"
        "WinAutocorrect uses the word forms (unmunched) in lexicon.tsv.\n"
        "The README of the release follows; the copyright and permission notice is binding.\n\n"
        + "=" * 78 + "\n" + txt, encoding="utf-8", newline="\n")

    gr_readme = RAW / "grammalecte" / "extracted" / "README_dict_fr.txt"
    gtxt = gr_readme.read_text(encoding="utf-8", errors="replace") if gr_readme.exists() else ""
    mpl = (LICENSES / "MPL-2.0.txt").read_text(encoding="utf-8", errors="replace") if (LICENSES / "MPL-2.0.txt").exists() else "(MPL-2.0 text: see MPL-2.0.txt)"
    (LICENSES / "Grammalecte-fr-dictionary.txt").write_text(
        "Dictionnaires orthographiques français (Grammalecte, ex-Dicollecte), version 7.7,\n"
        "dictionnaire « Toutes variantes ». Auteur : Olivier R. et contributeurs.\n"
        "https://grammalecte.net/\n\n"
        "Licence : Mozilla Public License 2.0 (MPL-2.0), as stated in the archive's README.\n"
        "WinAutocorrect ships the expanded (unmunched) word forms in lexicon.tsv. Under MPL-2.0 the\n"
        "data file keeps this notice; the rest of the application is not affected.\n\n"
        + "=" * 78 + "\nREADME_dict_fr.txt from the archive:\n\n" + gtxt
        + "\n" + "=" * 78 + "\n" + mpl, encoding="utf-8", newline="\n")

    lex_readme = RAW / "lexique383" / "extracted" / "Lexique383" / "README-Lexique.txt"
    ltxt = lex_readme.read_text(encoding="utf-8", errors="replace") if lex_readme.exists() else ""
    (LICENSES / "Lexique383.txt").write_text(
        "Lexique 3.83 - http://www.lexique.org\n"
        "New, B., Pallier, C., Brysbaert, M., Ferrand, L. (2004). Lexique 2: A new French lexical\n"
        "database. Behavior Research Methods, Instruments, & Computers, 36(3), 516-524.\n"
        "New, B., Brysbaert, M., Veronis, J., Pallier, C. (2007). The use of film subtitles to\n"
        "estimate word frequencies. Applied Psycholinguistics, 28(4), 661-677.\n\n"
        "License: Creative Commons Attribution-ShareAlike 4.0 International (CC BY-SA 4.0),\n"
        "see CC-BY-SA-4.0.txt. WinAutocorrect uses the per-million frequencies (freqfilms2,\n"
        "freqlivres) and the lemma/POS columns; the derived frequency values in lexicon.tsv are\n"
        "distributed under the same CC BY-SA 4.0 terms.\n\n"
        + "=" * 78 + "\nREADME-Lexique.txt from the archive:\n\n" + ltxt, encoding="utf-8", newline="\n")

    meta = None
    try:
        dist = importlib.metadata.distribution("wordfreq")
        meta = dist.read_text("METADATA") or ""
    except Exception:
        meta = ""
    lic_section = ""
    if meta:
        i = meta.find("## License")
        lic_section = meta[i:] if i >= 0 else ""
    (LICENSES / "wordfreq.txt").write_text(
        f"wordfreq {wordfreq_version()} - Robyn Speer - https://github.com/rspeer/wordfreq\n\n"
        "Code: Apache License 2.0 (see Apache-2.0.txt). Data: Creative Commons Attribution-ShareAlike\n"
        "4.0 (see CC-BY-SA-4.0.txt). WinAutocorrect uses the 'large' English and French frequency\n"
        "lists to fill the fpm column of lexicon.tsv; that derived column is CC BY-SA 4.0.\n\n"
        "Credits required by wordfreq's data sources (from the package METADATA):\n\n"
        + "=" * 78 + "\n" + lic_section, encoding="utf-8", newline="\n")

    (LICENSES / "Leipzig-Corpora.txt").write_text(
        "Leipzig Corpora Collection (Deutscher Wortschatz, Universität Leipzig)\n"
        "https://wortschatz.uni-leipzig.de/en  -  https://downloads.wortschatz-leipzig.de/corpora/\n\n"
        "Corpora used (build-only, to count unigrams and bigrams), 1,000,000 sentences each:\n"
        "  eng_news_2024_1M            English news, 2024\n"
        "  eng-com_web-public_2018_1M  English web text, 2018\n"
        "  eng_wikipedia_2016_1M       English Wikipedia, 2016\n"
        "  fra_news_2023_1M            French news, 2023\n"
        "  fra-ca_web_2020_1M          Canadian French web text, 2020\n"
        "  fra_wikipedia_2021_1M       French Wikipedia, 2021\n"
        "(before 2026-12-13: eng_news_2024_300K and fra_news_2023_300K)\n\n"
        "Citation: D. Goldhahn, T. Eckart & U. Quasthoff: Building Large Monolingual Dictionaries at\n"
        "the Leipzig Corpora Collection: From 100 to 200 Languages. In: Proceedings of the 8th\n"
        "International Language Resources and Evaluation (LREC'12), 2012.\n\n"
        "License: the collection's Terms of Usage (https://wortschatz.uni-leipzig.de/en/usage) state\n"
        "CC BY 4.0 for the downloadable corpora (per docs/research/02-correction-engine.md §7, which\n"
        "also notes a general CC BY-NC statement on the same page). The page could not be re-read\n"
        "from a script on 2026-12-03 (JavaScript bot check), so the derived n-gram tables are\n"
        "treated as BUILD-ONLY until the terms are confirmed by hand. Attribution is given either way.\n",
        encoding="utf-8", newline="\n")


def write_sources_md(path: Path = BUILD / "SOURCES.md", fed_extra: dict | None = None) -> list[dict]:
    rows = []
    for s in SOURCES:
        version = s["version"] or (wordfreq_version() if s["key"] == "wordfreq" else "?")
        hashes = []
        for fp in s["files"]:
            if fp.exists():
                hashes.append((fp, sha256_file(fp), fp.stat().st_size))
            else:
                hashes.append((fp, "MISSING", 0))
        rows.append({**s, "version": version, "hashes": hashes})
    lines = ["# Data sources", "",
             f"Downloaded {DOWNLOAD_DATE}. Generated by `tools/data/build_all.py`; do not edit by hand.",
             "All raw files live in `data/raw/<source>/` (one subfolder per source, not in git).",
             "Per-source attribution files: `data/licenses/`.", ""]
    for r in rows:
        lines.append(f"## {r['name']}")
        lines.append("")
        lines.append(f"- Version: {r['version']}")
        lines.append(f"- Downloaded: {DOWNLOAD_DATE}")
        for u in r["urls"]:
            lines.append(f"- URL: <{u}>")
        lines.append(f"- License: {r['license']}")
        lines.append(f"- Attribution file: `data/licenses/{r['license_file']}`")
        lines.append(f"- Ship or build-only: {r['ship']}")
        lines.append(f"- Feeds: {r['fed']}")
        if r["notes"]:
            lines.append(f"- Notes: {r['notes']}")
        lines.append("- Files (SHA256):")
        for fp, h, size in r["hashes"]:
            rel = fp.relative_to(ROOT).as_posix() if fp.is_relative_to(ROOT) else str(fp)
            lines.append(f"  - `{rel}` ({human_size(size)}): `{h}`")
        lines.append("")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    return rows
