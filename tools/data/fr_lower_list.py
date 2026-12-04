"""Hand list for the `fr_lower` flag: French words that are never capitalised
mid-sentence (02-correction-engine.md §6.1).

Lemmas only; inflections are taken from Lexique 3.83 (lemme column) and,
for lemmas Lexique does not know, generated with regular French endings and
kept only if the Grammalecte lexicon contains them.
"""

DAYS = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"]

MONTHS = ["janvier", "février", "mars", "avril", "mai", "juin", "juillet",
          "août", "aout", "septembre", "octobre", "novembre", "décembre"]

# Nationality / regional adjectives and language names (masculine singular).
# Nouns of nationality take a capital (un Français), adjectives and language
# names do not (le français, une voiture française); only the lowercase forms
# are flagged, so the capitalised noun is untouched.
NATIONALITIES = """
français anglais allemand espagnol italien portugais néerlandais hollandais
belge suisse luxembourgeois autrichien polonais tchèque slovaque hongrois
roumain bulgare grec turc russe ukrainien biélorusse lituanien letton estonien
finlandais suédois norvégien danois islandais irlandais écossais gallois
britannique européen américain canadien québécois acadien mexicain brésilien
argentin chilien colombien péruvien vénézuélien bolivien équatorien uruguayen
paraguayen cubain haïtien dominicain jamaïcain chinois japonais coréen
vietnamien thaïlandais indonésien malais malaisien philippin indien pakistanais
bangladais srilankais népalais tibétain mongol kazakh ouzbek afghan iranien
irakien israélien palestinien libanais syrien jordanien saoudien yéménite
émirati qatari koweïtien omanais égyptien marocain algérien tunisien libyen
mauritanien sénégalais malien ivoirien burkinabé nigérien nigérian camerounais
congolais gabonais tchadien centrafricain togolais béninois ghanéen guinéen
kényan ougandais tanzanien rwandais burundais éthiopien érythréen somalien
soudanais angolais mozambicain zambien zimbabwéen namibien botswanais
sud-africain malgache mauricien comorien djiboutien australien néo-zélandais
arabe hébreu hébraïque latin catalan basque breton corse occitan provençal
alsacien lorrain flamand wallon croate serbe bosniaque slovène albanais
macédonien kosovar monténégrin maltais chypriote arménien géorgien azéri
persan kurde hindi ourdou bengali tamoul swahili wolof créole yiddish
espéranto sanskrit mandarin cantonais gaélique romand tessinois africain
asiatique océanien antillais martiniquais guadeloupéen réunionnais guyanais
polynésien tahitien néo-calédonien calédonien parisien lyonnais marseillais
bordelais toulousain nantais lillois strasbourgeois niçois montréalais
scandinave slave germanique anglophone francophone hispanique hispanophone
germanophone latino-américain nord-américain sud-américain maghrébin berbère
kabyle amérindien inuit eurasien méditerranéen balkanique baltique nordique
européen occidental oriental caucasien tzigane birman cambodgien
laotien singapourien taïwanais hongkongais tibétain bhoutanais maldivien
andorran monégasque liechtensteinois saint-marinais
"""

LANGUAGE_ONLY = """
latin grec ancien espéranto sanskrit yiddish hébreu araméen copte
"""


def lemmas() -> list[str]:
    seen: list[str] = []
    for block in (DAYS, MONTHS, NATIONALITIES.split(), LANGUAGE_ONLY.split()):
        for w in block:
            if w not in seen:
                seen.append(w)
    return seen


def regular_inflections(lemma: str) -> set[str]:
    """Generate plausible inflected forms of a nationality adjective."""
    out = {lemma}
    if lemma.endswith(("s", "x")):
        ms = lemma
        fs = lemma + "e"
        out |= {ms, fs, fs + "s"}
    elif lemma.endswith("ien") or lemma.endswith("éen"):
        fs = lemma + "ne"
        out |= {lemma + "s", fs, fs + "s"}
    elif lemma.endswith("c"):
        fs = lemma + "que"
        out |= {lemma + "s", fs, fs + "s"}
    elif lemma.endswith("e"):
        out |= {lemma + "s"}
    elif lemma.endswith("eu"):
        out |= {lemma + "x", lemma + "s"}
    else:
        fs = lemma + "e"
        out |= {lemma + "s", fs, fs + "s"}
    return out
