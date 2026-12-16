"""Fits the weights of the moved-space decision (`Params::ps_weights`, crates/engine/src/pair.rs).

One logistic regression per number of typed words the dictionary does not know, on what
`slip-bench` prints with SLIP_DUMP=1 (one line per reading of a pair with its space moved):

    slip-bench slip  sentences.txt > d-slip-fr.tsv     the right readings, and wrong ones
    slip-bench typo  sentences.txt > d-typo-fr.tsv     all wrong: ordinary typos
    slip-bench clean sentences.txt > d-clean-fr.tsv    all wrong: text as it is

    python fit_pair.py d-*.tsv                         prints the Rust arrays and, per set, what
                                                       each threshold lets through

Needs numpy. The sentences must not be in the word-pair model, or every pair looks attested.
"""
import re
import sys

import numpy as np

WEIGHT = {"slip": 1.0, "typo": 1.0, "clean": 12.0, "real": 6.0}


def logistic(x, y, w, l2=0.1, rounds=40):
    mean, sd = x.mean(0), x.std(0)
    mean[0], sd[0] = 0, 1
    sd[sd < 1e-9] = 1
    z = (x - mean) / sd
    b = np.zeros(x.shape[1])
    for _ in range(rounds):
        p = 1 / (1 + np.exp(-np.clip(z @ b, -35, 35)))
        step = np.linalg.solve((z * (w * p * (1 - p))[:, None]).T @ z + l2 * np.eye(len(b)), z.T @ (w * (y - p)) - l2 * b)
        b += step
        if abs(step).max() < 1e-6:
            break
    c = b / sd
    c[0] = b[0] - (b[1:] * mean[1:] / sd[1:]).sum()
    return c


def main():
    rows, total = [], {}
    for f in sys.argv[1:]:
        kind, lang = re.search(r"d-(\w+)-(\w\w)", f).groups()
        for line in open(f, encoding="utf-8", errors="replace"):
            c = line.rstrip("\n").split("\t")
            if kind == "slip" and (c[0] == "N" or c[:2] == ["R", "1"]):
                total[lang] = total.get(lang, 0) + 1
            # (a reading that puts an accent back is never the right one here: not judged by this)
            if c[0] == "R" and c[4] == "0":
                rows.append((kind, lang, int(c[3]), kind == "slip" and c[1] == "1", [float(v) for v in c[5].split(",")]))
    kind, lang, unk = (np.array([r[i] for r in rows]) for i in range(3))
    y = np.array([r[3] for r in rows], float)
    x = np.array([r[4] for r in rows])
    w = np.array([WEIGHT[k] for k in kind])
    z = np.zeros(len(rows))
    for u in (0, 1, 2):
        m = np.minimum(unk, 2) == u
        b = np.round(logistic(x[m], y[m], w[m]), 3)
        z[m] = x[m] @ b
        print("                [" + ", ".join(f"{v:.3}" if abs(v) >= 100 else f"{v:.2f}" for v in b) + "],")
    for g in sorted(total):
        for u in (0, 1, 2):
            for t in (2, 3, 3.5, 4, 4.5, 5):
                m = (lang == g) & (np.minimum(unk, 2) == u) & (z >= t)
                wrong = ", ".join(f"{k} {int((m & (kind == k) & (y == 0)).sum())}" for k in WEIGHT)
                print(f"{g} {u} unknown, from {t}: {100 * y[m].sum() / total[g]:.2f}% right; wrong: {wrong}")


if __name__ == "__main__":
    main()
