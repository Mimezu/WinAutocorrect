"""A small pure-Python Hunspell affix expander ("unmunch").

Supports what the SCOWL English and Grammalecte French dictionaries use:
SET, FLAG (default / long / num / UTF-8), PFX/SFX with cross product,
continuation flags on affix rules (twofold suffixes, prefix-after-suffix,
suffix-after-prefix), FULLSTRIP, NEEDAFFIX, FORBIDDENWORD, ONLYINCOMPOUND,
KEEPCASE, NOSUGGEST, CIRCUMFIX. Compound rules are ignored (we only want the
simple word forms).

The expander is deliberately conservative: it never raises on an odd rule,
it just skips it, and it reports what it skipped.
"""

from __future__ import annotations

import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Iterable, Iterator


@dataclass
class Rule:
    flag: str
    strip: str
    add: str
    cont: tuple[str, ...]
    cond_re: re.Pattern | None   # None means "." (always matches)
    is_prefix: bool
    cross: bool

    def applies(self, word: str, fullstrip: bool) -> bool:
        if self.strip:
            if not fullstrip and len(word) <= len(self.strip):
                return False
            if self.is_prefix:
                if not word.startswith(self.strip):
                    return False
            elif not word.endswith(self.strip):
                return False
        if self.cond_re is not None and not self.cond_re.search(word):
            return False
        return True

    def apply(self, word: str) -> str:
        if self.is_prefix:
            base = word[len(self.strip):] if self.strip else word
            return self.add + base
        base = word[: len(word) - len(self.strip)] if self.strip else word
        return base + self.add


@dataclass
class Aff:
    flag_mode: str = "char"
    fullstrip: bool = False
    needaffix: str | None = None
    forbidden: str | None = None
    onlyincompound: str | None = None
    keepcase: str | None = None
    nosuggest: str | None = None
    circumfix: str | None = None
    pfx: dict[str, list[Rule]] = field(default_factory=dict)
    sfx: dict[str, list[Rule]] = field(default_factory=dict)
    pfx_cross: dict[str, bool] = field(default_factory=dict)
    sfx_cross: dict[str, bool] = field(default_factory=dict)
    skipped_rules: int = 0

    # ---- flag parsing -------------------------------------------------
    def split_flags(self, s: str) -> tuple[str, ...]:
        if not s:
            return ()
        if self.flag_mode == "long":
            if len(s) % 2:
                s = s + " "
            return tuple(s[i:i + 2] for i in range(0, len(s), 2))
        if self.flag_mode == "num":
            return tuple(x for x in s.split(",") if x)
        return tuple(s)  # char / UTF-8: one code point per flag


def _cond_to_regex(cond: str, is_prefix: bool) -> re.Pattern | None:
    if cond == "." or cond == "":
        return None
    out = []
    i = 0
    while i < len(cond):
        c = cond[i]
        if c == "[":
            j = cond.find("]", i + 1)
            if j < 0:
                out.append(re.escape(c))
                i += 1
                continue
            inner = cond[i + 1:j]
            neg = inner.startswith("^")
            if neg:
                inner = inner[1:]
            inner = inner.replace("\\", "\\\\").replace("]", "\\]").replace("^", "\\^").replace("-", "\\-")
            out.append("[" + ("^" if neg else "") + inner + "]")
            i = j + 1
        else:
            out.append(re.escape(c))
            i += 1
    body = "".join(out)
    return re.compile("^" + body) if is_prefix else re.compile(body + "$")


def parse_aff(path: Path) -> Aff:
    aff = Aff()
    with open(path, encoding="utf-8", errors="replace") as f:
        lines = [ln.rstrip("\n").rstrip("\r") for ln in f]
    # Pass 1: FLAG must be known before any PFX/SFX is parsed.
    for ln in lines:
        parts = ln.split()
        if len(parts) >= 2 and parts[0] == "FLAG":
            aff.flag_mode = parts[1].lower()
            if aff.flag_mode == "utf-8":
                aff.flag_mode = "char"
    header_counts: dict[tuple[str, str], int] = {}
    for ln in lines:
        if not ln or ln.startswith("#"):
            continue
        parts = ln.split()
        key = parts[0]
        if key == "FULLSTRIP":
            aff.fullstrip = True
        elif key == "NEEDAFFIX" and len(parts) > 1:
            aff.needaffix = parts[1]
        elif key == "FORBIDDENWORD" and len(parts) > 1:
            aff.forbidden = parts[1]
        elif key == "ONLYINCOMPOUND" and len(parts) > 1:
            aff.onlyincompound = parts[1]
        elif key == "KEEPCASE" and len(parts) > 1:
            aff.keepcase = parts[1]
        elif key == "NOSUGGEST" and len(parts) > 1:
            aff.nosuggest = parts[1]
        elif key == "CIRCUMFIX" and len(parts) > 1:
            aff.circumfix = parts[1]
        elif key in ("PFX", "SFX"):
            is_prefix = key == "PFX"
            if len(parts) >= 4 and parts[2] in ("Y", "N") and parts[3].isdigit() and (key, parts[1]) not in header_counts:
                # header line: PFX flag cross count
                header_counts[(key, parts[1])] = int(parts[3])
                (aff.pfx_cross if is_prefix else aff.sfx_cross)[parts[1]] = parts[2] == "Y"
                (aff.pfx if is_prefix else aff.sfx).setdefault(parts[1], [])
                continue
            if len(parts) < 4:
                aff.skipped_rules += 1
                continue
            flag = parts[1]
            strip = "" if parts[2] == "0" else parts[2]
            add_field = parts[3]
            cond = parts[4] if len(parts) > 4 else "."
            if "/" in add_field:
                add, cont_s = add_field.split("/", 1)
            else:
                add, cont_s = add_field, ""
            if add == "0":
                add = ""
            try:
                cond_re = _cond_to_regex(cond, is_prefix)
            except re.error:
                aff.skipped_rules += 1
                continue
            rule = Rule(flag, strip, add, aff.split_flags(cont_s), cond_re, is_prefix,
                        (aff.pfx_cross if is_prefix else aff.sfx_cross).get(flag, True))
            (aff.pfx if is_prefix else aff.sfx).setdefault(flag, []).append(rule)
    return aff


@dataclass
class DicEntry:
    stem: str
    flags: tuple[str, ...]


def parse_dic(path: Path, aff: Aff) -> Iterator[DicEntry]:
    with open(path, encoding="utf-8", errors="replace") as f:
        first = True
        for ln in f:
            ln = ln.rstrip("\n").rstrip("\r")
            if first:
                first = False
                if ln.strip().isdigit():
                    continue
            if not ln or ln.startswith("#") or ln.startswith("\t"):
                continue
            # morphological fields come after a tab
            word_part = ln.split("\t", 1)[0]
            # a '/' escaped as '\/' belongs to the word
            m = re.match(r"^((?:\\/|[^/])*)(?:/(.*))?$", word_part)
            if not m:
                continue
            stem = m.group(1).replace("\\/", "/")
            flags = aff.split_flags(m.group(2) or "")
            if stem:
                yield DicEntry(stem, flags)


def expand_entry(entry: DicEntry, aff: Aff,
                 skip_prefix_rule: Callable[[Rule], bool] | None = None,
                 skip_suffix_rule: Callable[[Rule], bool] | None = None,
                 max_forms: int = 20000) -> set[str]:
    """All surface forms of one dictionary entry (Hunspell semantics, no compounds)."""
    stem, flags = entry.stem, set(entry.flags)
    forms: set[str] = set()
    fullstrip = aff.fullstrip
    if aff.forbidden and aff.forbidden in flags:
        return forms
    if aff.onlyincompound and aff.onlyincompound in flags:
        return forms
    if not (aff.needaffix and aff.needaffix in flags):
        forms.add(stem)

    def sfx_rules(flag: str) -> list[Rule]:
        rs = aff.sfx.get(flag, [])
        if skip_suffix_rule:
            rs = [r for r in rs if not skip_suffix_rule(r)]
        return rs

    def pfx_rules(flag: str) -> list[Rule]:
        rs = aff.pfx.get(flag, [])
        if skip_prefix_rule:
            rs = [r for r in rs if not skip_prefix_rule(r)]
        return rs

    def is_affix_flag(flag: str) -> bool:
        return flag in aff.sfx or flag in aff.pfx

    # Level-1 suffix forms: (form, rule) so prefixes can cross with them.
    suffixed: list[tuple[str, Rule]] = []
    for fl in flags:
        for r in sfx_rules(fl):
            if r.applies(stem, fullstrip):
                w1 = r.apply(stem)
                forms.add(w1)
                suffixed.append((w1, r))
                # continuation flags of the suffix rule
                for cf in r.cont:
                    if aff.circumfix and cf == aff.circumfix:
                        continue
                    for r2 in sfx_rules(cf):        # twofold suffix
                        if r2.applies(w1, fullstrip):
                            w2 = r2.apply(w1)
                            forms.add(w2)
                            if r.cross and r2.cross:
                                suffixed.append((w2, r2))
                    for p2 in pfx_rules(cf):        # prefix allowed by the suffix
                        if p2.applies(w1, fullstrip):
                            forms.add(p2.apply(w1))
            if len(forms) > max_forms:
                return forms

    for fl in flags:
        for p in pfx_rules(fl):
            if p.applies(stem, fullstrip):
                w1 = p.apply(stem)
                forms.add(w1)
                for cf in p.cont:                   # suffix allowed by the prefix
                    if aff.circumfix and cf == aff.circumfix:
                        continue
                    for r2 in sfx_rules(cf):
                        if r2.applies(w1, fullstrip):
                            forms.add(r2.apply(w1))
            if p.cross:                              # cross product with stem suffixes
                for (ws, rs) in suffixed:
                    if rs.cross and p.applies(ws, fullstrip):
                        forms.add(p.apply(ws))
            if len(forms) > max_forms:
                return forms
    return forms


def unmunch(aff_path: Path, dic_path: Path,
            skip_prefix_rule: Callable[[Rule], bool] | None = None,
            skip_suffix_rule: Callable[[Rule], bool] | None = None,
            entry_filter: Callable[[DicEntry], bool] | None = None) -> Iterator[tuple[DicEntry, set[str]]]:
    aff = parse_aff(aff_path)
    for entry in parse_dic(dic_path, aff):
        if entry_filter and not entry_filter(entry):
            continue
        yield entry, expand_entry(entry, aff, skip_prefix_rule, skip_suffix_rule)


def load_aff(aff_path: Path) -> Aff:
    return parse_aff(aff_path)
