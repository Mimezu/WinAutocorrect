"""Set 3: capitalisation (public, data/eval/caps.tsv).

Sentence starts (EN/FR, after . ! ? and at field start), English i / i'm / i've…, THe -> The,
negative cases (after e.g., Dr., a colon, mid-sentence), French fr_lower words that must stay
lowercase mid-sentence, existing capitals that must never be lowered, ALL-CAPS tokens.
"""
from __future__ import annotations

import random

from evalcommon import WORD_RE, Row, boundary_after, context_before, log, tokens_with_spans

FR_LOWER = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche",
            "janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre",
            "novembre", "décembre", "français", "anglais", "américain", "canadien", "québécois", "allemand",
            "espagnol", "italien", "chinois", "japonais", "russe", "portugais", "belge", "suisse"]
FR_LOWER_TEMPLATES = [
    "On se voit {w} prochain, ça te va ?", "Elle parle très bien {w} depuis l'enfance.",
    "Le rendez-vous est prévu pour {w} matin.", "Mon voisin est {w} et il cuisine divinement.",
    "Je commence mon nouveau travail en {w}.", "Nous partons le premier {w} au matin.",
    "C'est un film {w} que je recommande.", "Il apprend le {w} depuis deux ans.",
    "La réunion de {w} est annulée.", "Chaque {w} je vais nager.",
]
EN_UPPER = {"monday": "Monday", "tuesday": "Tuesday", "friday": "Friday", "sunday": "Sunday", "january": "January",
            "march": "March", "july": "July", "october": "October", "december": "December", "french": "French",
            "english": "English", "canadian": "Canadian", "german": "German", "spanish": "Spanish"}
EN_UPPER_TEMPLATES = ["We can meet on {w} if that works.", "The report is due in {w} this year.",
                      "She speaks {w} fluently.", "My {w} class starts next week.", "Every {w} we go hiking."]
ABBREV_EN = ["I like citrus fruit, e.g.", "Use the proper tool, i.e.", "We bought apples, pears, etc.",
             "Please call Dr.", "It was Mr.", "See p.", "They compared it vs.", "The meeting is at approx.",
             "Here is the list:", "Then he added:"]
ABBREV_FR = ["J'aime les agrumes, p. ex.", "Demandez à M.", "Il faut prévoir des fruits, des légumes, etc.",
             "Voir p.", "Le budget est d'env.", "Voici la liste :", "Puis il a ajouté :", "Adressez-vous à Mme"]
ALLCAPS = ["NASA", "HTML", "API", "USB", "PDF", "GPU", "CPU", "SNCF", "ONU", "RATP", "TGV", "JSON", "WOW", "RAM", "OK",
           "URL", "FAQ", "UNESCO", "BBC", "CNRS"]
ALLCAPS_TEMPLATES = {"en": ["I read about it on the {w} website.", "The {w} report came out today.", "{w} is mentioned twice."],
                     "fr": ["J'ai lu un article sur le site de la {w} hier.", "Le rapport {w} est sorti aujourd'hui.", "{w} est cité deux fois."]}
PROPER_MID = {"en": ["Paris", "London", "Marie", "Thomas", "Canada", "Europe", "Google", "Windows"],
              "fr": ["Paris", "Londres", "Marie", "Thomas", "Canada", "Europe", "Lundi", "Janvier"]}
PROPER_TEMPLATES = {"en": ["We flew to {w} last spring.", "I think {w} would agree with you.", "Ask {w} about it tomorrow."],
                    "fr": ["Nous sommes allés à {w} au printemps.", "Je pense que {w} serait d'accord.", "Demande à {w} demain."]}
I_FORMS = {"i": "I", "i'm": "I'm", "i've": "I've", "i'll": "I'll", "i'd": "I'd"}


def _first_word(s):
    m = WORD_RE.search(s)
    return (m.group(0), m.start(), m.end()) if m else None


def _mid_word_rows(sentence, word, lang, rng, src, lower_typed=True, expected=None) -> Row | None:
    for w, a, b in tokens_with_spans(sentence):
        if w.lower() == word.lower() and a > 0:
            typed = w.lower() if lower_typed else w
            return Row("", context_before(sentence, a), typed, expected or w, lang, "caps", boundary=boundary_after(sentence, b), src=src)
    return None


def build(lex, sents, rng: random.Random) -> list[Row]:
    rows: list[Row] = []
    for lang in ("en", "fr"):
        pool = sents.sample("tatoeba", lang, 400, rng)
        pairs = list(zip(pool[0::2], pool[1::2]))
        # sentence starts after . ! ? — previous sentence as context
        n = 0
        for prev, cur in pairs:
            fw = _first_word(cur)
            if not fw or len(fw[0]) < 2 or fw[0].lower() in I_FORMS:
                continue
            w, a, b = fw
            if a != 0 or not w[0].isupper() or w[1:] != w[1:].lower():
                continue
            if not lex.is_strict_word(w.lower(), lang) or lex.count(w, lang) < 20:  # skip names
                continue
            ctx = prev if n % 4 else ""  # every 4th row: field start, no context
            if ctx and n % 3 == 0:
                ctx = ctx[:-1] + rng.choice(["!", "?"])
            rows.append(Row("", ctx, w.lower(), w, lang, "caps", boundary=boundary_after(cur, b), src="sentence-start"))
            n += 1
            if n >= 60:
                break
        # THe -> The on sentence starts (shift held one key too long)
        n = 0
        for s in pool[120:]:
            fw = _first_word(s)
            if not fw or len(fw[0]) < 3 or not fw[0].isalpha():
                continue
            w, a, b = fw
            if a != 0 or not w[0].isupper() or w[1:] != w[1:].lower() or not lex.is_strict_word(w.lower(), lang):
                continue
            if lex.count(w.lower(), lang) < 20:
                continue
            rows.append(Row("", "", w[:2].upper() + w[2:], w, lang, "caps", boundary=boundary_after(s, b), src="shift-held"))
            n += 1
            if n >= 20:
                break
        # mid-sentence words must stay lowercase (negative: no sentence start here)
        n = 0
        for s in pool[200:]:
            toks = [(w, a, b) for w, a, b in tokens_with_spans(s) if a > 0 and w.isalpha() and w == w.lower() and len(w) >= 3]
            if not toks:
                continue
            w, a, b = rng.choice(toks)
            rows.append(Row("", context_before(s, a), w, w, lang, "caps", boundary=boundary_after(s, b), src="mid-sentence"))
            n += 1
            if n >= 20:
                break
        # after abbreviations / colon: no capital
        abbr = ABBREV_EN if lang == "en" else ABBREV_FR
        words = [w for w in sents.sample("tatoeba", lang, 80, rng) for w in [_first_word(w)[0].lower()] if len(w) >= 4 and w.isalpha()]
        for i, ctx in enumerate(abbr * 2):
            w = words[i % len(words)]
            rows.append(Row("", ctx, w, w, lang, "caps", src="abbreviation"))
        # ALL-CAPS tokens stay
        for i, w in enumerate(ALLCAPS[:10] if lang == "en" else ALLCAPS[10:]):
            s = ALLCAPS_TEMPLATES[lang][i % 3].format(w=w)
            r = _mid_word_rows(s, w, lang, rng, "allcaps", lower_typed=False)
            if r is None:
                r = Row("", "", w, w, lang, "caps", boundary=boundary_after(s, len(w)), src="allcaps")
            rows.append(r)
        # existing capitals are never lowered
        for i, w in enumerate(PROPER_MID[lang]):
            s = PROPER_TEMPLATES[lang][i % 3].format(w=w)
            rows.append(_mid_word_rows(s, w, lang, rng, "keep-capital", lower_typed=False))
    # English i / i'm / i've …
    en = sents.sample("tatoeba", "en", 2500, rng)
    done = {k: 0 for k in I_FORMS}
    for s in en:
        for w, a, b in tokens_with_spans(s):
            k = w.lower()
            if k in I_FORMS and done[k] < (20 if k == "i" else 6):
                typed = k
                rows.append(Row("", context_before(s, a), typed, I_FORMS[k], "en", "caps", boundary=boundary_after(s, b), src="english-i"))
                done[k] += 1
                break
    # French lowercase words mid-sentence (days, months, nationalities, languages)
    fr = sents.sample("tatoeba", "fr", 20000, rng, strict=False)
    found = {w: 0 for w in FR_LOWER}
    for s in fr:
        for w, a, b in tokens_with_spans(s):
            if w in found and a > 0 and found[w] < 2:
                rows.append(Row("", context_before(s, a), w, w, "fr", "caps", boundary=boundary_after(s, b), src="fr_lower"))
                found[w] += 1
    for i, w in enumerate(FR_LOWER):
        s = FR_LOWER_TEMPLATES[i % len(FR_LOWER_TEMPLATES)].format(w=w)
        rows.append(_mid_word_rows(s, w, "fr", rng, "fr_lower"))
        if i % 3 == 0:  # typed with a capital mid-sentence: never lowered
            rows.append(_mid_word_rows(s, w, "fr", rng, "fr_lower-keep-capital", lower_typed=False, expected=w.capitalize()))
    # English weekday/month/language mid-sentence: case-only real-word fix (switchable in the spec)
    for i, (lo, up) in enumerate(EN_UPPER.items()):
        s = EN_UPPER_TEMPLATES[i % len(EN_UPPER_TEMPLATES)].format(w=up)
        rows.append(_mid_word_rows(s, up, "en", rng, "en-proper-adjective"))
    rows = [r for r in rows if r is not None]
    # fix the "keep-capital" FR rows: typed is the capitalised form
    for r in rows:
        if r.src == "fr_lower-keep-capital":
            r.typed = r.expected
    log(f"[caps] {len(rows)} rows")
    return rows
