"""Read the pinned HCM1 v3 wire format; never update the production model."""
import hashlib
import json
from pathlib import Path
import struct
import sys

import torch


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


@torch.no_grad()
def restore(model, path, bounds):
    data = bytearray(path.read_bytes())
    offset = 0

    def read(fmt):
        nonlocal offset
        result = struct.unpack_from('<' + fmt, data, offset)
        offset += struct.calcsize('<' + fmt)
        return result

    def tensor(param):
        nonlocal offset
        flat = torch.frombuffer(data, dtype=torch.float16, count=param.numel(), offset=offset)
        param.copy_(flat.view_as(param))
        offset += 2 * param.numel()

    def linear(layer):
        if read('3I') != (*layer.weight.shape, int(layer.bias is not None)):
            raise ValueError(f'incompatible layer at {offset}')
        tensor(layer.weight)
        if layer.bias is not None:
            tensor(layer.bias)

    if read('4s8I') != (b'HCM1', 3, 128, 4, 64, 4, 4, 4, 5):
        raise ValueError('expected text v3 HCM1')
    for layer in model.role_projs:
        linear(layer)
    for layer in model.layers:
        for key in 'wq_l wk_l w_ml wq_r wk_r w_mr mix_val mix_gate'.split():
            linear(getattr(layer, key))
        tensor(layer.out_norm.weight)
    for key in 'decision q_gap mouth slot_q slot_k ptr_q ptr_k'.split():
        linear(getattr(model, key + '_head'))
    cr = model.clamped_relay
    model.clamp_after_layer, t1, t2, cr.rel_decay = read('Ifff')
    cr.tau1.fill_(t1)
    cr.tau2.fill_(t2)
    tensor(cr.bos)
    linear(cr.wq_in)
    linear(cr.wk_in)
    for key in 'l1 r1 l2 r2 p8 q8'.split():
        tensor(getattr(cr, key))
    linear(cr.mix_val)
    linear(cr.mix_gate)
    tensor(cr.out_norm.weight)
    b1, b2, lo, hi = read('4f')
    if max(abs(lo - bounds[0]), abs(hi - bounds[1])) > 1e-7:
        raise ValueError('dynamic gate bounds mismatch')
    cr.gate_base1.fill_(b1)
    cr.gate_base2.fill_(b2)
    for gate in cr.gate_matrices():
        tensor(gate)
    if offset != len(data) or not 0 <= model.clamp_after_layer < len(model.layers):
        raise ValueError('invalid relay or trailing payload')


@torch.no_grad()
def check_import(model, ref):
    cases = json.loads(ref.read_text())['cases']
    worst = 0.
    for case in cases:
        def slots(key):
            return torch.tensor([[s[key] for s in case['slots']]])
        roles = slots('role')
        out = model(torch.tensor([case['goal_vec']]), slots('vec'), slots('meta').float(),
                    roles, torch.ones_like(roles, dtype=torch.bool))[0]
        for v, key in zip(out, ['ref_dec_logits', 'q_visual_target', 'q_gap', 'q_mouth_conclusion', 'slot_scores']):
            expected = torch.tensor(case[key]).float()
            torch.testing.assert_close(v[0], expected, atol=0.002, rtol=0.001)
            worst = max(worst, float((v[0] - expected).abs().max()))
    if not cases:
        raise ValueError('no parity references')
    return {'reference_cases': len(cases), 'max_abs': worst}


@torch.no_grad()
def features(root, actions, device):
    root = Path(root).resolve()
    sys.path.insert(0, str(root / 'scripts'))
    import hcom1_clamped_v2 as core
    from train_vision_hippo_a100 import FrozenHCE1Encoder
    from train_reasoning_layer_v3_a100 import ROLE_TEXT_RULE

    ck = root / 'checkpoints'
    src = ck / 'hcom1_text_r5c_v3_dyngate' / 'hcom1_text_r5c_v3_dyngate.hcom1'
    ear = ck / 'hippo1_clause_256d_v7' / 'hippo1_clause_256d_v7.hce1'
    model = core.HCOM1ClampedReasoner(dynamic_gate=True, gate_rank=0, dropout=0.).eval()
    restore(model, src, (core.DYN_TAU_MIN, core.DYN_TAU_MAX))
    model.requires_grad_(False)
    info = check_import(model, src.with_name('ref_parity.json'))
    enc = FrozenHCE1Encoder(ear, device)
    # Same encoder and pooling, separate frozen query / key projections.
    text = enc.encode_queries(list(actions))
    enc.proj_q = enc.proj_k
    keys = enc.encode_queries(list(actions))
    q = torch.stack([text[a] for a in actions]).to(device)
    slots = torch.stack([keys[a] for a in actions]).to(device).unsqueeze(1)
    roles = torch.full(slots.shape[:2], ROLE_TEXT_RULE, device=device)
    out = model.to(device)(q, slots, torch.zeros(len(q), 1, 4, device=device), roles,
                           torch.ones_like(roles, dtype=torch.bool))[0]
    h = out[-1]
    info.update(hce1=digest(ear), hcom1=digest(src), feature_rank=int(torch.linalg.matrix_rank(h)))
    if info['feature_rank'] != len(actions):
        raise ValueError('indistinguishable action features')
    return h, info
