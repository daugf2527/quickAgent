"""Post-hoc only: compare the two next probes at the SAME visited prefix."""
from argparse import ArgumentParser
from collections import Counter, defaultdict
import gzip
import hashlib
import json
from pathlib import Path

from hrem import snapshot
from method_memory import partition, world_for


def compare(folder):
    report = json.loads((folder / 'r6.json').read_text(encoding='utf8'))
    ledger = folder / 'ledger.jsonl.gz'
    if hashlib.sha256(ledger.read_bytes()).hexdigest() != report['ledger']:
        raise ValueError('ledger checksum')
    groups = defaultdict(Counter)
    with gzip.open(ledger, 'rt', encoding='utf8') as f:
        for line in f:
            row = json.loads(line)
            mode, domain = row['mode'], row['domain']
            if mode in ('cover', 'free'):
                continue
            _, test = partition(row['split'])
            world, _ = world_for(test, row['seed'], domain == 'correction')
            for truth, events, actions in zip(world, row['logs'], row['decisions']):
                for i, d in enumerate(actions, len(events) - len(actions)):
                    a, b = (d['choices'][d[key]] for key in ('original', 'selected'))
                    if a == b:
                        continue
                    past = {e['x']: e['actual'] for e in events[:i]}
                    if a in past or b in past or b != events[i]['x']:
                        raise ValueError('inconsistent step')
                    alternative = snapshot({**past, a: truth[a]})[0]
                    delta = sum(int(y == t) - int(x == t) for x, y, t in
                                zip(alternative, events[i]['after'], truth))
                    for tag in ('all', domain, 'prefix_' + str(i)):
                        counts = groups[mode + '/' + tag]
                        counts['better' if delta > 0 else 'worse' if delta < 0 else 'equal'] += 1
                        counts['changed'] += 1
                        counts['net_cells'] += delta
    for mode, counts in report['counts'].items():
        if counts['recalled'] and groups[mode + '/all']['changed'] != counts['changed']:
            raise ValueError('change count')
    return groups


if __name__ == '__main__':
    ap = ArgumentParser()
    ap.add_argument('folder', type=Path)
    folder = ap.parse_args().folder
    stats = compare(folder)
    (folder / 'credit.json').write_text(json.dumps(stats, indent=2), encoding='utf8')
    print('HCE', stats['hce/all'])
