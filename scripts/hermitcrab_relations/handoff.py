"""Verify the published relation lab and stage optional inputs without touching originals."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys

SRC = Path(__file__).resolve().parent
ROOT = SRC.parents[1]
DOC = ROOT / 'docs/hermitcrab-relations'


def sha(path):
    h = hashlib.sha256()
    with path.open('rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''):
            h.update(block)
    return h.hexdigest()


def verify(manifest, cache):
    expected = {DOC / k: v['sha256'] for k, v in manifest['artifacts'].items()}
    for item in manifest['models'].values():
        expected[ROOT / item['local']] = item['sha256']
    for k, digest in manifest['dd2'].items():
        expected[ROOT / k] = digest
    if cache:
        for k, (_, digest) in manifest['cache201'].items():
            expected[cache / k] = digest
    errors = []
    for path, digest in expected.items():
        if not path.is_file() or sha(path) != digest:
            errors.append(str(path))
    if errors:
        raise SystemExit('Missing or changed assets:\n' + '\n'.join(errors))
    count = 0
    for n in range(8, 17):
        folder = DOC / f'r{n}'
        info = json.loads((folder / 'fit.json').read_text(encoding='utf8'))
        for name, digest in info['source'].items():
            if sha(SRC / name) != digest:
                raise SystemExit(f'R{n} source mismatch: {name} (check LF / local edits)')
        checkpoints = sorted(sha(p) for p in folder.glob('*.pt'))
        if checkpoints != sorted(row['sha'] for row in info['runs']):
            raise SystemExit(f'R{n} checkpoint set mismatch')
        count += len(checkpoints)
    print(f'OK: {len(expected)} files; R8-R16: {count} fitted checkpoints', flush=True)


def copy(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    with src.open('rb') as f, dst.open('xb') as g:
        shutil.copyfileobj(f, g, 1 << 20)


def prepare(out, manifest, cache):
    # The historical scripts require these exact directory names and byte hashes.
    out.mkdir(parents=True, exist_ok=False)
    for key in manifest['artifacts']:
        if key.startswith('frozen/'):
            copy(DOC / key, out / key)
    for name, item in manifest['models'].items():
        copy(ROOT / item['local'], out / 'frozen' / name)
    copy(DOC / 'r1.json', out / 'r1/report.json')
    copy(DOC / 'r1/features.pt', out / 'r1/features.pt')
    if cache:
        for key, item in manifest['artifacts'].items():
            if key.startswith(('r7/', 'r7b/', 'r7d/')):
                _, run, folder, name = item['remote'].split('/')
                copy(DOC / key, out / run / folder / name)
        for key in manifest['cache201']:
            copy(cache / key, out / key)
    print('Prepared', out)


def replay(out):
    out.mkdir(parents=True, exist_ok=False)
    args = ['--prior', DOC / 'r15', '--fit', DOC / 'r16', '--out', out / 'replay']
    for script in ('r16_replay.py', 'r16_audit.py'):
        subprocess.run([sys.executable, '-Bu', SRC / script, *args], check=True)
    def read(folder):
        return json.loads((folder / 'report.json').read_text(encoding='utf8'))['splits']
    if read(out / 'replay') != read(DOC / 'r16'):
        raise SystemExit('Replay passed internal audit but differs from the published metrics')
    print('R16: all seven score tables and paired comparisons match')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cache', type=Path, help='optional R7 cache root (201: experiments/)')
    group = parser.add_mutually_exclusive_group()
    group.add_argument('--prepare', type=Path, help='new directory for R1/R6 and optional R7 inputs')
    group.add_argument('--replay', type=Path, help='new directory for CPU R16 replay and audit')
    args = parser.parse_args()
    manifest = json.loads((DOC / 'handoff.json').read_text(encoding='utf8'))
    verify(manifest, args.cache)
    if args.prepare:
        prepare(args.prepare, manifest, args.cache)
    if args.replay:
        replay(args.replay)


if __name__ == '__main__':
    main()
