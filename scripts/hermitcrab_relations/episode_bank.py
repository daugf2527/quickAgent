"""Build split-local HCE1 v7 banks. Keys are projected separately from queries."""
from argparse import ArgumentParser
import gzip
import json
from pathlib import Path
from random import Random
import sys

import torch
from torch.nn.functional import normalize

from backbone import digest
from episode_context import K, describe, diversify, source_episodes
from fit_methods import SPLITS
from method_memory import partition

HCE_SHA = 'ee01bfeff07f286f1526faefc6ccb7d6237499ba0d3d110e9025bf64de787443'


class Encoder:
    def __init__(self, root, device):
        root = root.resolve()
        p = root / 'checkpoints/hippo1_clause_256d_v7/hippo1_clause_256d_v7.hce1'
        if digest(p) != HCE_SHA:
            raise ValueError('unexpected HCE1 v7 artifact')
        sys.path.insert(0, str(root / 'scripts'))
        from train_vision_hippo_a100 import FrozenHCE1Encoder
        self.net = FrozenHCE1Encoder(p, torch.device(device))
        self.queries = {}

    def encode(self, texts, keys=False):
        if any(len(t) > self.net.max_seq_len for t in texts):
            raise ValueError('truncated experience')
        cache = {} if keys else self.queries
        missing = list(dict.fromkeys(t for t in texts if t not in cache))
        if missing:
            old = self.net.proj_q
            try:
                if keys:
                    self.net.proj_q = self.net.proj_k
                cache.update(self.net.encode_queries(missing, batch_size=128))
            finally:
                self.net.proj_q = old
        return torch.stack([cache[t] for t in texts])


def validate(records, split):
    train, test = partition(split)
    allowed = set(sum(train.values(), []))
    held = set(sum(test.values(), []))
    if allowed & (held | {255 ^ x for x in held}):
        raise ValueError('split overlap')
    if any(r['condition'] not in allowed for r in records):
        raise ValueError('target record in bank')


class Bank:
    def __init__(self, folder, split, encoder):
        manifest = json.loads((folder / 'bank.json').read_text(encoding='utf8'))
        if manifest['encoder'] != HCE_SHA:
            raise ValueError('incompatible encoder')
        info = manifest['splits'][str(split)]
        self.encoder = encoder
        data = folder / f'{split}.json.gz'
        keys = folder / f'{split}.pt'
        if digest(data) != info['records'] or digest(keys) != info['keys']:
            raise ValueError('invalid experience index')
        with gzip.open(data, 'rt', encoding='utf8') as f:
            records = json.load(f)
        validate(records, split)
        dense = torch.load(keys, map_location='cpu', weights_only=True)
        if dense.shape != (len(records), info['width']) or not torch.isfinite(dense).all():
            raise ValueError('bad keys')
        self.pages = {}
        for k in range(1, 6):
            ids = [i for i, r in enumerate(records) if r['step'] == k]
            # Randomize storage order once per page so equal scores do not favor
            # the first rule family in the source generator. IDs use this order.
            Random(split * 10 + k).shuffle(ids)
            rows = [records[i] for i in ids]
            vectors = normalize(torch.tensor([r['vector'] for r in rows], dtype=torch.float32))
            self.pages[k] = rows, dense[ids], vectors

    def lookup(self, mode, events, vector, rng):
        rows, keys, features = self.pages[len(events)]
        if mode == 'random':
            order = rng.sample(range(len(rows)), len(rows))
        else:
            if mode in ('hce', 'hybrid'):
                q = self.encoder.encode([describe(events)])[0]
                semantic = keys @ q
            if mode in ('structure', 'hybrid'):
                v = normalize(torch.tensor([vector], dtype=torch.float32))[0]
                structural = features @ v
            if mode == 'hce':
                ranking = semantic
            elif mode == 'structure':
                ranking = structural
            elif mode == 'hybrid':
                ranking = (semantic + structural) / 2
            else:
                raise ValueError(mode)
            order = ranking.argsort(descending=True, stable=True).tolist()
        ids = diversify(order, rows, K)
        return ids, [rows[i] for i in ids]


@torch.no_grad()
def main():
    ap = ArgumentParser()
    ap.add_argument('--root', type=Path, required=True)
    ap.add_argument('--out', type=Path, required=True)
    ap.add_argument('--device', default='cpu')
    args = ap.parse_args()
    torch.set_num_threads(1)
    encoder = Encoder(args.root, args.device)
    args.out.mkdir(parents=True, exist_ok=False)
    info = dict(encoder=HCE_SHA, splits={}, device=args.device)
    for split in SPLITS:
        records = list(source_episodes(split))
        validate(records, split)
        texts = [r['text'] for r in records]
        keys = encoder.encode(texts, keys=True)
        data, vectors = args.out / f'{split}.json.gz', args.out / f'{split}.pt'
        with gzip.open(data, 'wt', encoding='utf8') as f:
            json.dump(records, f, ensure_ascii=False, separators=(',', ':'))
        torch.save(keys, vectors)
        info['splits'][split] = dict(size=len(records), unique=len(set(texts)), width=keys.size(1),
                                     longest=max(map(len, texts)), records=digest(data), keys=digest(vectors))
        print(split, info['splits'][split], flush=True)
    (args.out / 'bank.json').write_text(json.dumps(info, indent=2), encoding='utf8')
    print('bank complete')


if __name__ == '__main__':
    main()
