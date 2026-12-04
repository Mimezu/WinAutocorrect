"""Aggregate llama-bench JSONL results: median of per-run avg_ts over the 3 runs, as Markdown.
Usage: python -I aggregate.py <results dir>
"""
import glob, json, os, statistics, sys
from collections import defaultdict

res = sys.argv[1]
groups = defaultdict(lambda: defaultdict(list))  # label -> key -> [avg_ts per run]
meta = {}
for path in sorted(glob.glob(os.path.join(res, '*-run*.jsonl'))):
    label = os.path.basename(path).split('-run')[0]
    with open(path, encoding='utf-8') as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            r = json.loads(line)
            key = (r['n_threads'], r['n_depth'], r['n_prompt'], r['n_gen'])
            groups[label][key].append((r['avg_ts'], r['stddev_ts'], r['avg_ns']))
            meta.setdefault(label, (r['backends'], r['gpu_info'], r['build_number'], r['model_type'], r['model_size']))

def test_name(d, p, g):
    base = f'pp{p}' if p else f'tg{g}'
    return f'{base} @d{d}' if d else base

for label in sorted(groups):
    be, gpu, build, mt, ms = meta[label]
    print(f'\n### {label}  (backend {be}{", " + gpu if gpu else ""}, build {build}, {mt}, {ms/1e6:.0f} MB)\n')
    print('| test | threads | runs | median t/s | min..max t/s | ms per test (median) | ms/token |')
    print('|---|---|---|---|---|---|---|')
    for key in sorted(groups[label], key=lambda k: (k[0], k[1], k[3] > 0, k[2], k[3])):
        t, d, p, g = key
        vals = groups[label][key]
        ts = [v[0] for v in vals]
        med = statistics.median(ts)
        ntok = p if p else g
        ms_test = ntok / med * 1000
        print(f'| {test_name(d, p, g)} | {t} | {len(ts)} | {med:.1f} | {min(ts):.1f}..{max(ts):.1f} | {ms_test:.1f} | {1000/med:.2f} |')
