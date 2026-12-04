"""Validate test-set files against docs/M1-DATA-CONTRACT.md.

Usage:  py -I tools/eval/validate.py [paths…]   (default: data/eval and data/eval-private)
Exit code 1 if any file fails.
"""
from __future__ import annotations

import sys
import unicodedata
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from evalcommon import EVAL_PRIV, EVAL_PUB, HEADER, KINDS, LANGS, LAYOUTS, TAG_ORDER  # noqa: E402

KNOWN_KEYS = set(TAG_ORDER)


def validate_tsv(path: Path) -> list[str]:
    errs: list[str] = []
    raw = path.read_bytes()
    if raw.startswith(b"\xef\xbb\xbf"):
        errs.append("has a UTF-8 BOM")
    if b"\r" in raw:
        errs.append("contains CR (must be \\n line ends)")
    text = raw.decode("utf-8")
    if unicodedata.normalize("NFC", text) != text:
        errs.append("not NFC")
    lines = text.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    if not lines or lines[0].split("\t") != HEADER:
        errs.append(f"bad header: {lines[0] if lines else '<empty>'}")
        return errs
    ids = set()
    for n, line in enumerate(lines[1:], 2):
        f = line.split("\t")
        if len(f) != 5:
            errs.append(f"line {n}: {len(f)} fields")
            continue
        id_, ctx, typed, expected, tags = f
        if not id_ or id_ in ids:
            errs.append(f"line {n}: duplicate or empty id {id_!r}")
        ids.add(id_)
        if not typed or not expected:
            errs.append(f"line {n}: empty typed/expected")
        if any(c.isspace() for c in typed) or any(c.isspace() for c in expected):
            errs.append(f"line {n}: whitespace inside typed/expected")
        if ctx != ctx.strip() or "  " in ctx:
            errs.append(f"line {n}: context not trimmed/collapsed")
        kv = {}
        for part in tags.split(";"):
            if "=" not in part:
                errs.append(f"line {n}: bad tag {part!r}")
                continue
            k, v = part.split("=", 1)
            if k in kv:
                errs.append(f"line {n}: duplicate tag {k}")
            kv[k] = v
        if kv.get("lang") not in LANGS:
            errs.append(f"line {n}: lang={kv.get('lang')!r}")
        if kv.get("kind") not in KINDS:
            errs.append(f"line {n}: kind={kv.get('kind')!r}")
        if "first" in kv and kv["first"] != "yes":
            errs.append(f"line {n}: first={kv['first']!r}")
        if "layout" in kv and kv["layout"] not in LAYOUTS:
            errs.append(f"line {n}: layout={kv['layout']!r}")
        if "boundary" in kv and len(kv["boundary"]) != 1:
            errs.append(f"line {n}: boundary={kv['boundary']!r}")
        if "window" in kv and (not kv["window"] or any(not w for w in kv["window"].split("|"))):
            errs.append(f"line {n}: empty window word")
        for k in kv:
            if k not in KNOWN_KEYS:
                errs.append(f"line {n}: unknown tag key {k!r}")
        if kv.get("kind") in ("name", "clean") and typed != expected:
            errs.append(f"line {n}: kind={kv.get('kind')} but typed != expected")
        if kv.get("kind") in ("typo", "accent") and typed == expected:
            errs.append(f"line {n}: kind={kv.get('kind')} but typed == expected")
        if kv.get("kind") == "accent" and kv.get("lang") not in ("fr", "mix"):
            errs.append(f"line {n}: accent row not lang=fr/mix")
    return errs


def validate_clean(path: Path) -> list[str]:
    errs = []
    raw = path.read_bytes()
    if raw.startswith(b"\xef\xbb\xbf"):
        errs.append("has a UTF-8 BOM")
    if b"\r" in raw:
        errs.append("contains CR")
    if b"\t" in raw:
        errs.append("contains a tab")
    text = raw.decode("utf-8")
    if unicodedata.normalize("NFC", text) != text:
        errs.append("not NFC")
    return errs


def main(argv: list[str]) -> int:
    paths = [Path(a) for a in argv] or [EVAL_PUB, EVAL_PRIV]
    files: list[Path] = []
    for p in paths:
        if p.is_dir():
            files += sorted(p.glob("*.tsv")) + sorted(p.glob("clean_*.txt"))
        elif p.exists():
            files.append(p)
    bad = 0
    for f in files:
        errs = validate_tsv(f) if f.suffix == ".tsv" else validate_clean(f)
        n = sum(1 for _ in open(f, encoding="utf-8")) - (1 if f.suffix == ".tsv" else 0)
        status = "OK " if not errs else "BAD"
        print(f"{status} {f.relative_to(f.parents[2]) if len(f.parents) > 2 else f}  ({n} rows)")
        for e in errs[:20]:
            print("     ", e)
        if len(errs) > 20:
            print(f"      … {len(errs) - 20} more")
        bad += bool(errs)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
