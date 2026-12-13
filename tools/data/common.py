"""Shared helpers for the M1 data pipeline.

Everything here is pure Python; no third-party imports so that the helpers
can be used before the venv is checked.
"""

from __future__ import annotations

import ctypes
import hashlib
import os
import sys
import time
import unicodedata
from pathlib import Path

TOOLS_DIR = Path(__file__).resolve().parent          # tools/data
ROOT = TOOLS_DIR.parent.parent                       # project root
RAW = ROOT / "data" / "raw"
BUILD = ROOT / "data" / "build"
LICENSES = ROOT / "data" / "licenses"

# Raw source locations (one subfolder per source, see SOURCES.md).
SCOWL_DIR = RAW / "scowl"
GRAMMALECTE_DIR = RAW / "grammalecte" / "extracted"
LEXIQUE_TSV = RAW / "lexique383" / "extracted" / "Lexique383" / "Lexique383.tsv"
LEIPZIG_EN = RAW / "leipzig_en" / "extracted" / "eng_news_2024_300K" / "eng_news_2024_300K-sentences.txt"
LEIPZIG_FR = RAW / "leipzig_fr" / "extracted" / "fra_news_2023_300K" / "fra_news_2023_300K-sentences.txt"
# The 1M-sentence sets (2026-12-13), each in data/raw/leipzig1m/<name>/extracted/<name>/.
LEIPZIG_1M_NAMES = {
    "en": ["eng_news_2024_1M", "eng-com_web-public_2018_1M", "eng_wikipedia_2016_1M"],
    "fr": ["fra_news_2023_1M", "fra-ca_web_2020_1M", "fra_wikipedia_2021_1M"],
}
LEIPZIG_1M = {lang: [RAW / "leipzig1m" / n / "extracted" / n / f"{n}-sentences.txt" for n in names] for lang, names in LEIPZIG_1M_NAMES.items()}


def lower_priority() -> None:
    """Run at BELOW_NORMAL priority on Windows so a foreground game is not hurt."""
    if os.name != "nt":
        return
    try:
        BELOW_NORMAL_PRIORITY_CLASS = 0x00004000
        k32 = ctypes.windll.kernel32
        k32.SetPriorityClass(k32.GetCurrentProcess(), BELOW_NORMAL_PRIORITY_CLASS)
    except Exception:  # pragma: no cover - best effort only
        pass


def nfc(s: str) -> str:
    return unicodedata.normalize("NFC", s)


def sha256_file(path: Path, bufsize: int = 1 << 20) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            b = f.read(bufsize)
            if not b:
                break
            h.update(b)
    return h.hexdigest()


def write_tsv(path: Path, header: list[str], rows, extra_first_line: str | None = None) -> int:
    """Write a contract TSV: UTF-8, NFC, '\\n' line ends, no quoting.

    `rows` yields sequences of str/number. Returns the number of data rows
    written (not counting header or the extra line).
    """
    path.parent.mkdir(parents=True, exist_ok=True)
    n = 0
    tmp = path.with_suffix(path.suffix + ".tmp")
    with open(tmp, "w", encoding="utf-8", newline="\n") as f:
        f.write("\t".join(header) + "\n")
        if extra_first_line is not None:
            f.write(extra_first_line + "\n")
        for row in rows:
            cells = []
            for c in row:
                c = str(c)
                if "\t" in c or "\n" in c or "\r" in c:
                    raise ValueError(f"field contains tab/newline: {c!r}")
                cells.append(c)
            f.write("\t".join(cells) + "\n")
            n += 1
    os.replace(tmp, path)
    return n


def fmt_fpm(x: float) -> str:
    """Frequency per million as a compact decimal string ('0' if unknown)."""
    if not x or x <= 0:
        return "0"
    if x >= 100:
        return f"{x:.1f}".rstrip("0").rstrip(".")
    if x >= 1:
        return f"{x:.2f}".rstrip("0").rstrip(".")
    s = f"{x:.4g}"
    if "e" in s:
        s = f"{x:.8f}".rstrip("0")
    return s


class Timer:
    def __init__(self, label: str):
        self.label = label

    def __enter__(self):
        self.t0 = time.time()
        log(f"{self.label}...")
        return self

    def __exit__(self, *exc):
        log(f"{self.label} done in {time.time() - self.t0:.1f}s")


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", file=sys.stderr, flush=True)


def human_size(n: int) -> str:
    for unit in ("B", "KB", "MB", "GB"):
        if n < 1024 or unit == "GB":
            return f"{n:.1f} {unit}" if unit != "B" else f"{n} B"
        n /= 1024
    return f"{n} B"
