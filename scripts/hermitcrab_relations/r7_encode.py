"""Batch the frozen HCE1 Q/K and HCOM1 single-clause encoding once for R7."""
import argparse
from collections import Counter
import gzip
import json
from pathlib import Path
import sys

import torch

from backbone import check_import, digest, restore
from r7_tasks import build, run, LABELS

PINS = ('ee01bfeff07f286f1526faefc6ccb7d6237499ba0d3d110e9025bf64de787443',
        '5d1137a0a3e4ed6a6ad1d6ec2fbd7e904b585e364ece326a7e5100c22baca293')


@torch.no_grad()
def encode(root, texts, device):
    sys.path.insert(0, str(root / 'scripts'))
    import hcom1_clamped_v2 as core
    from train_vision_hippo_a100 import FrozenHCE1Encoder
    from train_reasoning_layer_v3_a100 import ROLE_TEXT_RULE

    ck = root / 'checkpoints'
    ear = ck / 'hippo1_clause_256d_v7' / 'hippo1_clause_256d_v7.hce1'
    brain = ck / 'hcom1_text_r5c_v3_dyngate' / 'hcom1_text_r5c_v3_dyngate.hcom1'
    if (digest(ear), digest(brain)) != PINS:
        raise ValueError('wrong checkpoint')
    model = core.HCOM1ClampedReasoner(dynamic_gate=True, gate_rank=0, dropout=0.).eval()
    restore(model, brain, (core.DYN_TAU_MIN, core.DYN_TAU_MAX))
    info = check_import(model, brain.with_name('ref_parity.json'))
    model.requires_grad_(False).to(device)
    enc = FrozenHCE1Encoder(ear, torch.device(device))
    if max(map(len, texts)) > enc.max_seq_len:
        raise ValueError('truncation')
    info['unknown_chars'] = sorted(set(''.join(texts)) - set(enc.char_to_id))
    if set(info['unknown_chars']) - set('：，。'):
        raise ValueError(info['unknown_chars'])
    info.update(hce1=PINS[0], hcom1=PINS[1])
    proj = enc.proj_q
    output = []
    for start in range(0, len(texts), 2048):
        chunk = texts[start:start+2048]
        enc.proj_q = proj
        q = torch.stack(list(enc.encode_queries(chunk).values())).to(device)
        enc.proj_q = enc.proj_k
        k = torch.stack(list(enc.encode_queries(chunk).values())).to(device)
        roles = torch.full((len(chunk), 1), ROLE_TEXT_RULE, dtype=torch.long, device=device)
        mask = torch.ones_like(roles, dtype=torch.bool)
        meta = torch.zeros(len(chunk), 1, 4, device=device)
        h = model(q, k[:, None], meta, roles, mask)[0][-1]
        output.append(torch.cat((q, k, h), 1).float().cpu())
        if start % 16384 == 0:
            print('encoded', start + len(chunk), '/', len(texts), flush=True)
    return torch.cat(output), info


def main():
    p = argparse.ArgumentParser()
    p.add_argument('--root', type=Path, required=True)
    p.add_argument('--out', type=Path, required=True)
    p.add_argument('--device', default='cuda')
    args = p.parse_args()
    args.out.mkdir(parents=True, exist_ok=False)
    texts, rules, groups = build()
    plan = {tag: dict(Counter(LABELS[y] for _, _, y in rows)) for tag, rows in groups.items()}
    print('built', len(texts), plan, flush=True)
    x, info = encode(args.root.resolve(), texts, args.device)
    if not torch.isfinite(x).all() or x.shape != (len(texts), 320):
        raise ValueError('invalid features')
    gold = torch.tensor([[run(r, s) for s in range(8)] for r in rules])
    pairs = {tag: torch.tensor(rows) for tag, rows in groups.items()}
    torch.save(dict(x=x, gold=gold, pairs=pairs), args.out / 'features.pt')
    with gzip.open(args.out / 'corpus.json.gz', 'wt', encoding='utf8') as f:
        json.dump(dict(texts=texts, rules=rules, groups=groups), f, ensure_ascii=False)
    info.update(counts=plan, sentences=len(texts), features=digest(args.out / 'features.pt'),
                corpus=digest(args.out / 'corpus.json.gz'), source=digest(Path(__file__).with_name('r7_tasks.py')))
    (args.out / 'data.json').write_text(json.dumps(info, indent=2, ensure_ascii=False), encoding='utf8')
    print('R7 data complete', info['features'])


if __name__ == '__main__':
    main()
