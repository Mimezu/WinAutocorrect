"""Set 5: names and invented words (all expected unchanged).

public  data/eval/names.tsv          LLM-invented fantasy names (BridgeControl, generic prompt) and
                                     programmatically invented names one edit from a common word
private data/eval-private/names.tsv  names found in the user's WoW Forever addon Lua and SavedVariables
                                     (read locally, never sent anywhere) and the user's project names

Every name appears in several sentence frames: EN and FR, sentence start and mid-sentence,
first sighting (first=yes, no window) and seen-before (window= lists it, context mentions it).
"""
from __future__ import annotations

import random
import re
from pathlib import Path

import llm
from evalcommon import Row, log, nfc

PROMPT_NAMES = (
    "Invent 60 original fantasy names for characters, places and factions in a role-playing world "
    "(elven, dwarven, orcish, human, draconic and demonic styles, plus some that look French-inspired). "
    "Each name is a single word of 4 to 11 letters, capitalised, pronounceable, and must not be a real word, a real "
    "place, a real person or a name from any existing game, book or film. At most 5 may contain an inner "
    "apostrophe. Output only a JSON array of 60 strings."
)
PROMPT_NEAR = (
    "Invent 40 original single-word fantasy character names that are each exactly one letter-swap, one letter "
    "substitution or one added/removed letter away from a common English or French word, so that a naive spell "
    "checker would wrongly 'correct' them (examples of the idea: Thorne/throne, Marhen/marchen - do not reuse these). "
    "Capitalised, 5 to 9 letters, pronounceable, not real words or existing names. "
    "Output only a JSON array of 40 strings."
)
PROJECT_NAMES = ["Mosaic", "BridgeControl", "WowHelper", "MKO", "Halo", "PETAL", "Resonance", "TenMinuteGoblin",
                 "CompanionJournal", "FrameGambit", "BindCards", "GamepadCompanion", "RPVoice", "NEV", "Dailies"]

# {n} = the name. Frames whose name is the first word test the sentence-start case.
EN_START = ["{n} walked into the tavern and sat by the fire.", "{n} is the only one who knows the way.",
            "{n} never answered the letter.", "{n} laughed and ordered another drink."]
EN_MID = ["We met {n} near the old bridge last night.", "Then I asked {n} about the missing key.",
          "Everyone says {n} is hiding in the hills.", "The guild sent {n} to scout ahead.",
          "I think {n} would like this song.", "She waved at {n} from across the square."]
EN_SEEN = ["{n} was late again, and {n} knew it.", "We met in {n}, and {n} felt like home.",
           "I told {n} twice, but {n} just smiled."]
FR_START = ["{n} est arrivé hier soir, trempé jusqu'aux os.", "{n} ne répond jamais aux lettres.",
            "{n} connaît le chemin mieux que personne.", "{n} a ri et commandé une autre bière."]
FR_MID = ["Nous avons croisé {n} près du vieux pont.", "Puis j'ai demandé à {n} où était la clé.",
          "Tout le monde dit que {n} se cache dans les collines.", "La guilde a envoyé {n} en reconnaissance.",
          "Je pense que {n} aimerait cette chanson.", "Elle a salué {n} de l'autre côté de la place."]
FR_SEEN = ["{n} était encore en retard, et {n} le savait.", "On s'est vus à {n}, et {n} m'a semblé familier.",
           "J'ai dit à {n} deux fois, mais {n} a juste souri."]
NAME_RE = re.compile(r"^[A-Z][a-zà-ÿ]{2,}(?:['’][A-Za-zà-ÿ][a-zà-ÿ]+)?$")
WORD_FOR_NEAR_RE = re.compile(r"^[a-z]{5,8}$")


def _frame_rows(name: str, lang: str, frames_start, frames_mid, frames_seen, rng: random.Random, others: list[str],
                src: str) -> list[Row]:
    """Four rows per (name, lang): start+first, mid+first, mid+seen (window), start+seen (window)."""
    rows = []
    win_other = rng.sample(others, min(2, len(others)))
    # 1. sentence start, first sighting, no window
    s = rng.choice(frames_start).format(n=name)
    rows.append(_row(s, name, 0, lang, first=True, src=src))
    # 2. mid-sentence, first sighting, no window
    s = rng.choice(frames_mid).format(n=name)
    rows.append(_row(s, name, 0, lang, first=True, src=src))
    # 3. second occurrence in the same text, with the name in the window
    s = rng.choice(frames_seen).format(n=name)
    rows.append(_row(s, name, 1, lang, window=[name] + win_other, src=src))
    # 4. mid-sentence, not first, window has the name but context does not mention it
    s = rng.choice(frames_mid).format(n=name)
    rows.append(_row(s, name, 0, lang, window=win_other + [name], src=src))
    return rows


def _row(sentence: str, name: str, occurrence: int, lang: str, first=False, window=None, src=None) -> Row:
    idx = -1
    for _ in range(occurrence + 1):
        idx = sentence.find(name, idx + 1)
    end = idx + len(name)
    ctx = sentence[:idx].strip()
    bd = sentence[end] if end < len(sentence) and not sentence[end].isspace() else None
    return Row("", ctx, name, name, lang, "name", first=first, window=window or [], boundary=bd, src=src)


def _clean_names(raw: list[str], lex, allow_known=False) -> list[str]:
    out, seen = [], set()
    for n in raw:
        n = nfc(n).replace("’", "'").strip().strip(".,")
        for part in n.split():  # "Elowen Thistlebrook" -> two names
            if not NAME_RE.match(part) or len(part) < 4:
                continue
            k = part.lower()
            if k in seen:
                continue
            if not allow_known and lex.is_word(k.replace("'", "")):
                continue
            seen.add(k)
            out.append(part)
    return out


def _namelike(c: str, base: str | None = None) -> bool:
    """Reject candidates that read as typos rather than names (Studnets, Heello, Attenedd …)."""
    c = c.lower()
    if len(c) < 5 or sum(ch in "aeiouy" for ch in c) < 2:
        return False
    if re.search(r"[^aeiouy]{4}|(.)\1\1|[^aeiouy]{3}$", c):
        return False
    if c.endswith(("s", "ed", "ly", "ing", "er")):  # inflected shapes look like misspelt words
        return False
    doubles = set(re.findall(r"(.)\1", c))
    if base is None:
        return not doubles
    return doubles <= set(re.findall(r"(.)\1", base))


def near_word_names(lex, rng: random.Random, n: int) -> list[str]:
    """Capitalised non-words exactly one edit from a moderately common EN/FR word (the 02 §4.2 hard case).

    Only transpositions and vowel substitutions, on words of middling frequency (150–3000 Tatoeba hits),
    so the result could pass for a name (Thorne/throne) rather than an obvious slip (Studnets).
    """
    common = sorted(w for l in ("en", "fr") for w, c in lex.tatoeba[l].items()
                    if WORD_FOR_NEAR_RE.match(w) and 150 <= c <= 3000)
    rng.shuffle(common)
    vowels = "aeiou"
    out, seen = ["Thorne"], {"thorne"}
    for w in common:
        if len(out) >= n:
            break
        # vowel substitutions read more like names (Sencere, Avinir) than transpositions (Kingodm): 70/30
        ops = ["sub", "trans"] if rng.random() < 0.7 else ["trans", "sub"]
        for op in ops:
            if op == "trans":  # inside the word only: a swapped ending (Rejectde) reads as a slip
                i = rng.randrange(1, len(w) - 2)
                c = w[:i] + w[i + 1] + w[i] + w[i + 2 :]
            else:
                idx = [i for i in range(1, len(w) - 2) if w[i] in vowels]
                if not idx:
                    continue
                i = rng.choice(idx)
                c = w[:i] + rng.choice(vowels.replace(w[i], "")) + w[i + 1 :]
            if c == w or c in seen or lex.is_word(c) or not _namelike(c, w):
                continue
            seen.add(c)
            out.append(c.capitalize())
            break
    return out


# --- private: names from the user's WoW files (local, read-only) ---------------------------------

WOW_DIRS = [Path(r"C:\games\World of Warcraft\_forever_\Interface\AddOns"),
            Path(r"C:\games\World of Warcraft\_forever_\WTF\Account")]
LOCALE_PATH_RE = re.compile(r"(?i)locali[sz]|locales?[\\/]|[\\/](deDE|esES|esMX|itIT|ptBR|ruRU|koKR|zhCN|zhTW|frFR)\b|_(deDE|esES|esMX|itIT|ptBR|ruRU|koKR|zhCN|zhTW|frFR)\.lua$")
LUA_TOKEN_RE = re.compile(r"(?<![\w'])([A-Z][a-z]{2,}(?:'[A-Za-z][a-z]+)?)(?![\w'])")
MAX_FILE = 30 * 1024 * 1024


def wow_names(lex, rng: random.Random, n: int) -> list[str]:
    from collections import Counter
    per_dir: list[Counter] = []
    files = 0
    for d in WOW_DIRS:
        counts: Counter = Counter()
        per_dir.append(counts)
        if not d.is_dir():
            continue
        for p in d.rglob("*.lua"):
            if LOCALE_PATH_RE.search(str(p.relative_to(d))):  # translation tables, not names
                continue
            try:
                if p.stat().st_size > MAX_FILE:
                    continue
                text = p.read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            files += 1
            for m in LUA_TOKEN_RE.finditer(text):
                counts[m.group(1)] += 1

    def candidates(counts: Counter, min_count: int) -> list[str]:
        out = []
        for tok, c in counts.most_common():
            if c < min_count or len(tok) < 4:
                continue
            k = tok.lower().replace("'", "")
            if lex.is_word(k) or lex.is_word(tok.lower()):
                continue
            if any(lex.is_word(part) for part in k.split("'") if len(part) > 3) and "'" in tok:
                continue
            out.append(tok)
        return out

    # SavedVariables first (the user's own characters, guild, zones, items), then addon code/data,
    # which still carries some untranslated German/Spanish strings from data files.
    saved = candidates(per_dir[1], 1) if len(per_dir) > 1 else []
    addons = [t for t in candidates(per_dir[0], 2) if t not in set(saved)]
    log(f"[names] wow: {files} lua files, {sum(len(c) for c in per_dir)} capitalised tokens,"
        f" {len(saved)} SavedVariables + {len(addons)} addon unknown-word candidates")
    rng.shuffle(saved)
    rng.shuffle(addons)
    k = min(len(saved), (n * 7) // 10)
    return saved[:k] + addons[: n - k]


def build_public(lex, rng: random.Random, refresh=False, offline=False) -> list[Row]:
    def get(name, prompt, calls):
        try:
            return llm.cached_list(name, prompt, 0 if offline else calls, refresh=refresh)
        except RuntimeError as e:
            log(f"[names] {e}; using cache")
            return llm.cached_list(name, prompt, 0)
    fantasy = _clean_names(get("fantasy_names", PROMPT_NAMES, 10), lex)
    near_llm = _clean_names(get("near_word_names", PROMPT_NEAR, 4), lex)
    near_llm = [x for x in near_llm if x.lower() not in {f.lower() for f in fantasy} and _namelike(x)][:50]
    near = near_word_names(lex, rng, 50)
    log(f"[names] fantasy={len(fantasy)} near(llm)={len(near_llm)} near(synth)={len(near)}")
    rows: list[Row] = []
    pool = fantasy + near_llm + near
    for i, nm in enumerate(fantasy[:500]):
        src = "llm-fantasy"
        rows += _frame_rows(nm, "en" if i % 2 == 0 else "fr", EN_START if i % 2 == 0 else FR_START,
                            EN_MID if i % 2 == 0 else FR_MID, EN_SEEN if i % 2 == 0 else FR_SEEN, rng, pool, src)
    for i, nm in enumerate(near_llm):
        lang = "en" if i % 2 == 0 else "fr"
        rows += _frame_rows(nm, lang, EN_START if lang == "en" else FR_START, EN_MID if lang == "en" else FR_MID,
                            EN_SEEN if lang == "en" else FR_SEEN, rng, pool, "llm-near-word")[:2]
    for i, nm in enumerate(near):
        lang = "en" if i % 2 == 0 else "fr"
        rows += _frame_rows(nm, lang, EN_START if lang == "en" else FR_START, EN_MID if lang == "en" else FR_MID,
                            EN_SEEN if lang == "en" else FR_SEEN, rng, pool, "synthetic-near-word")[:2]
    log(f"[names] public rows: {len(rows)}")
    return rows


def build_private(lex, rng: random.Random) -> list[Row]:
    rows: list[Row] = []
    wow = wow_names(lex, rng, 420)
    pool = wow + PROJECT_NAMES
    for i, nm in enumerate(wow):
        lang = "en" if i % 2 == 0 else "fr"
        fr = _frame_rows(nm, lang, EN_START if lang == "en" else FR_START, EN_MID if lang == "en" else FR_MID,
                         EN_SEEN if lang == "en" else FR_SEEN, rng, pool, "wow-files")
        rows += [fr[i % 4], fr[(i + 2) % 4]]  # two rows per name, rotating over the four frame types
    for nm in PROJECT_NAMES:
        for lang in ("en", "fr"):
            rows += _frame_rows(nm, lang, EN_START if lang == "en" else FR_START, EN_MID if lang == "en" else FR_MID,
                                EN_SEEN if lang == "en" else FR_SEEN, rng, pool, "project-names")[:2]
        # the project names are also typed in lowercase sometimes; known words must simply stay
        if lex.is_word(nm.lower()):
            s = f"I opened {nm.lower()} again this morning."
            rows.append(Row("", "I opened", nm.lower(), nm.lower(), "en", "name", src="project-names"))
    log(f"[names] private rows: {len(rows)}")
    return rows
