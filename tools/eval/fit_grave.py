"""Fits the weights that tell `à` from `a` (`Params::ag_weights`, `pair::grave_features`).

One logistic regression on what `slip-bench grave` prints with SLIP_DUMP=1 for French sentences
left out of the word-pair model: as written, and again in lower case without punctuation, half
of them run into the sentence before (the way people chat).

    python fit_grave.py d-grave-fr.tsv d-grave-chat.tsv

prints the Rust array, and what each threshold fixes and breaks. Needs numpy.
"""
import sys

import numpy as np

from fit_pair import logistic


def load(path):
    rows = [line.rstrip("\n").split("\t") for line in open(path, encoding="utf-8")]
    rows = [r for r in rows if len(r) == 7 and r[0] == "G"]
    return np.array([[float(v) for v in r[4].split(",")] for r in rows]), np.array([int(r[1]) for r in rows], float)


sets = [load(p) for p in sys.argv[1:]]
x, y = np.vstack([s[0] for s in sets]), np.concatenate([s[1] for s in sets])
b = np.round(logistic(x, y, np.ones(len(y))), 2)
print("[" + ", ".join(f"{v:.2f}" for v in b) + "],")
for path, (x, y) in zip(sys.argv[1:], sets):
    z = x @ b
    for t in (3, 4, 5, 6, 7):
        up, down = z >= t, z <= -t
        print(f"{path} from {t}: a -> à {100 * (up & (y == 1)).sum() / y.sum():.1f}% right, {(up & (y == 0)).sum()} wrong; à -> a {100 * (down & (y == 0)).sum() / (y == 0).sum():.1f}% right, {(down & (y == 1)).sum()} wrong")
