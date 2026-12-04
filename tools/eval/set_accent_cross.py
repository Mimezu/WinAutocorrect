"""Set 2b: cross-language accent cases (public, data/eval/accent_cross.tsv, src=cross).

French words whose unaccented form is a valid *English* word (or abbreviation): ça/ca, très/tres,
même/meme, déjà/deja, être/etre, thé/the, café/cafe, rôle/role, âge/age … On a US-International
keyboard these are the most valuable fixes, and the ones a naive "known word" gate refuses.

Three row types:
  lang=fr,  kind=accent : French context, stripped form typed, gold = accented word (must fix)
  lang=en,  kind=clean  : English twin using the same token as English (must NOT change)
  lang=mix, kind=accent : the language switches right before the word (hard case, visible)
"""
from __future__ import annotations

import random

from evalcommon import EVAL_PUB, Row, boundary_after, context_before, log, strip_accents, tokens_with_spans

# gold -> stripped. Only pairs whose stripped form is not itself a French word.
PAIRS = ["ça", "très", "même", "déjà", "être", "école", "thé", "café", "rôle", "hôtel", "âge", "pâté", "fête",
         "près", "voilà", "après", "tête", "forêt", "été", "rêve", "élève", "français", "intérêt", "arrêt",
         "fenêtre", "bientôt", "plutôt", "mêmes", "prêt", "hôpital"]
PER_PAIR_FR = 5

# The user's own examples, verbatim, plus a few frequent phrases.
FR_HAND = [
    ("Oui, c'est", "ca", "ça", None), ("Tu as", "tres", "très", None), ("On y va quand", "meme", "même", "."),
    ("Je suis", "deja", "déjà", None), ("C'est fait pour", "etre", "être", None), ("Les enfants sont à l'", "ecole", "école", "."),
    ("Merci, c'est", "tres", "très", None), ("Il est", "deja", "déjà", None), ("Je vais", "etre", "être", None),
    ("Ça va, et toi ? Moi", "ca", "ça", None), ("Une tasse de", "the", "thé", ","), ("On se retrouve au", "cafe", "café", "."),
    ("Il a joué un", "role", "rôle", None), ("Quel", "age", "âge", None), ("Ils sont partis", "apres", "après", None),
    ("Elle a mal à la", "tete", "tête", "."), ("Il fait chaud cet", "ete", "été", "."), ("Et", "voila", "voilà", ","),
    ("Il parle", "francais", "français", None), ("Nous sommes", "pres", "près", None), ("Rendez-vous à l'", "hotel", "hôtel", "."),
]

# English twins: the same tokens as ordinary English (or an abbreviation). Must stay.
EN_HAND = [
    ("The church dates from", "ca", "."), ("It was built", "ca", "."), ("Pottery from", "ca", "."),
    ("I saw that", "meme", None), ("That", "meme", None), ("The", "meme", None), ("Send me the", "meme", "."),
    ("We ordered the", "tres", None), ("Grandma's", "tres", None), ("A slice of", "tres", None),
    ("We watched", "la", None), ("She kept singing", "la", None), ("Ooh", "la", None), ("Shangri", "la", None),
    ("I think", "the", None), ("Pass me", "the", None),
    ("Let's grab a coffee at the", "cafe", "."), ("The", "cafe", None), ("A small", "cafe", None),
    ("She played a key", "role", None), ("His", "role", None), ("The lead", "role", None),
    ("We booked a", "hotel", None), ("The", "hotel", None), ("Our", "hotel", None),
    ("He died at the", "age", None), ("What", "age", None), ("In this day and", "age", ","),
    ("Spread the", "pate", None), ("A jar of", "pate", None), ("The village", "fete", None), ("Our summer", "fete", None),
    ("He is a", "pres", "."), ("Vice", "pres", "."), ("The", "pres", "."),
    ("And", "voila", ","), ("Then", "voila", ","), ("The", "elite", None), ("Her", "fiance", None), ("My", "resume", None),
    ("A", "cliche", None), ("Fancy", "decor", None), ("The", "premiere", None), ("Best", "wishes", None),
    ("Rene", "Descartes", None),
]
EN_TATOEBA_TOKENS = {"the": 10, "cafe": 6, "role": 8, "hotel": 8, "age": 8, "meme": 4, "la": 4, "voila": 2}

# Mixed: the French word is the first French token after English text.
MIX_TEMPLATES = [
    "Okay so that's exactly {w} and I'm done for tonight.|ça",
    "He just said {w} and walked out of the meeting.|ça",
    "That was {w} bien, honestly, thanks for cooking.|très",
    "The movie was {w} long but worth it.|très",
    "I'll call you later, {w} si je suis fatigué.|même",
    "We can do it tonight, {w} chose demain if you prefer.|même",
    "We're {w} late, so grab your coat.|déjà",
    "I have {w} vu that episode twice.|déjà",
    "Just try to {w} calme, okay?|être",
    "You need to {w} à l'heure tomorrow.|être",
    "Drop the kids at the {w} first, then we talk.|école",
    "Grab a {w} on the way, s'il te plaît.|thé",
    "Meet me at the {w} downtown around five.|café",
    "She played the {w} principal in the school play.|rôle",
    "What is your {w} again, if I may ask?|âge",
    "See you {w} le dîner, ok?|après",
    "My {w} hurts, j'ai trop lu today.|tête",
    "It's {w} fast on this laptop, trop bien.|plutôt",
    "I'll be there {w}, promis.|bientôt",
    "The kids are at the {w} until four.|école",
]


def _tatoeba_rows(sents, lex, rng, lang, gold, n, kind, strip=True) -> list[Row]:
    pool = sents.tatoeba[lang]
    idx = list(range(len(pool)))
    rng.shuffle(idx)
    rows = []
    for i in idx:
        s = pool[i]
        for w, a, b in tokens_with_spans(s):
            if w.lower() == gold.lower() and a > 0 and w == w.lower():
                typed = strip_accents(w) if strip else w
                rows.append(Row("", context_before(s, a), typed, w, lang, kind, boundary=boundary_after(s, b), src="cross"))
                break
        if len(rows) >= n:
            break
    return rows


def build(lex, sents, rng: random.Random) -> list[Row]:
    rows: list[Row] = []
    for ctx, typed, gold, bd in FR_HAND:
        rows.append(Row("", ctx, typed, gold, "fr", "accent", boundary=bd, src="cross"))
    for gold in PAIRS:
        sk = strip_accents(gold)
        if lex.is_dict_word(sk, "fr") and gold not in ("ça",):  # stripped form is French too: ambiguous, skip
            log(f"[accent_cross] skipping {gold}: '{sk}' is a French dictionary word")
            continue
        rows += _tatoeba_rows(sents, lex, rng, "fr", gold, PER_PAIR_FR, "accent")
    n_fr = len(rows)
    for ctx, typed, bd in EN_HAND:
        rows.append(Row("", ctx, typed, typed, "en", "clean", boundary=bd, src="cross"))
    for tok, n in EN_TATOEBA_TOKENS.items():
        rows += _tatoeba_rows(sents, lex, rng, "en", tok, n, "clean", strip=False)
    n_en = len(rows) - n_fr
    for t in MIX_TEMPLATES:
        tpl, gold = t.split("|")
        s = tpl.format(w=gold)
        a = s.index(gold)
        rows.append(Row("", context_before(s, a), strip_accents(gold), gold, "mix", "accent",
                        boundary=boundary_after(s, a + len(gold)), src="cross"))
    # also mine the generated mixed sentences: gold word right after an English-only word
    p = EVAL_PUB / "clean_mixed.txt"
    if p.exists():
        golds = set(PAIRS)
        for s in p.read_text(encoding="utf-8").splitlines():
            toks = list(tokens_with_spans(s))
            for i in range(1, len(toks)):
                w, a, b = toks[i]
                if w in golds and lex.only_in(toks[i - 1][0], "en"):
                    rows.append(Row("", context_before(s, a), strip_accents(w), w, "mix", "accent",
                                    boundary=boundary_after(s, b), src="cross"))
                    break
    log(f"[accent_cross] {n_fr} fr fixes, {n_en} en twins, {len(rows) - n_fr - n_en} mixed -> {len(rows)} rows")
    return rows
