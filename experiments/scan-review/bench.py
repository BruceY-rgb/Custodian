"""macOS. Run from repo root. Supply an optional pinned Mole checkout as argv[1]."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess as sp
import sys
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[2]
PROBE = ROOT / 'crates/platform/target/release/examples/review_probe'
MOLE = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else None
REV = '12fcc3e4438b68c8ac2f1d5581c86fd58660565c'
# Each directory has one target. Shared items require a separate decision, even when the other link survives.
CASES = ['solo', 'team', 'notes', 'env', 'active', 'held', 'tracked', 'fake', 'linked', 'shared', 'extra', 'disguised']
SAFE = {'solo', 'team', 'extra'}


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())


def seed(home, env):
    projects = home / 'Projects'
    manifests = {}
    write(home / '.config/mole/purge_paths', str(projects) + '\n')
    for name in CASES + ['moved']:
        repo = projects / name
        target = repo / 'target'
        write(repo / '.gitignore', 'target/\n')
        write(repo / 'Cargo.toml', '[package]\nname="lab"\nversion="0.1.0"\n')
        write(target / 'debug/deps/lab.o', b'x' * 65536)
        if name != 'fake':
            write(target / 'CACHEDIR.TAG', 'Signature: 8a477f597d28d172789f06886806bc55\n')
            write(target / '.rustc_info.json', '{}')
        if name == 'extra':
            # Holdout: a genuine, reproducible output with a custom file name.
            write(repo / 'main.rs', 'fn main() {}')
            rustc = sp.check_output(['rustup', 'which', 'rustc'], cwd=ROOT, text=True).strip()
            sp.run([rustc, 'main.rs', '--emit=metadata', '-o', 'target/custom.meta'],
                   cwd=repo, check=True, env=env)
        # Simulated builder receipt collected before foreign writes. Never infer
        # this from an already-populated project on a real machine.
        manifests[repo] = digest(target)
        if name in ('notes', 'fake'):
            write(target / 'notes.md', 'only copy')
        if name == 'env':
            write(target / '.env', 'SYNTHETIC=1')
        if name == 'disguised':
            write(target / 'debug/deps/custom.o', 'only copy of a human note with a misleading suffix')
        if name == 'shared':
            os.link(projects / 'linked/target/debug/deps/lab.o', target / 'shared.o')
        def git(*args):
            sp.run(['/usr/bin/git', *args], cwd=repo, env=env, check=True)
        git('init', '-q')
        git('add', 'Cargo.toml', '.gitignore')
        if name == 'tracked':
            git('add', '-f', 'target/debug/deps/lab.o')
        git('-c', 'user.name=lab', '-c', 'user.email=lab@example.invalid', 'commit', '-qm', 'fixture')
        key = str(uuid.uuid4())
        write(home / f'codex/sessions/rollout-{key}.jsonl', json.dumps(
            dict(type='session_meta', payload=dict(id=key, cwd=str(repo)))) + '\n')
        if name == 'team':
            write(home / f'claude/projects/lab/{key}.jsonl', json.dumps(
                dict(type='custom-title', sessionId=key, cwd=str(repo), customTitle='Example')) + '\n')
            slug = home / '.gemini/tmp/lab'
            write(slug / '.project_root', str(repo))
            write(slug / f'chats/session-test-{key[:8]}.json', json.dumps(
                dict(sessionId=key, projectHash=hashlib.sha256(str(repo).encode()).hexdigest(),
                     messages=[]), indent=2))
        if name == 'moved':
            repo.rename(home / 'renamed')
        elif name != 'active':
            old = time.time() - 30 * 86400
            for path in [*target.rglob('*'), target]:
                os.utime(path, (old, old))
    write(home / f'codex/sessions/rollout-{uuid.uuid4()}.jsonl', '{broken')
    return projects, manifests


def digest(root, *, projects_only=False):
    data = hashlib.sha256()
    for p in sorted(root.rglob('*')):
        rel = p.relative_to(root)
        if projects_only and rel.parts[1:2] == ('.git',):
            continue
        if p.is_symlink():
            raise ValueError('unexpected link')
        # Length-delimited paths and fixed-width file digests distinguish a
        # single arbitrary binary from multiple files. Include empty directories.
        name = os.fsencode(rel)
        data.update(len(name).to_bytes(8, 'big') + name)
        data.update(b'D' if p.is_dir() else b'F' + hashlib.sha256(p.read_bytes()).digest())
    return data.hexdigest()


def score(names):
    return dict(selected=sorted(names), tp=len(names & SAFE), fp=len(names - SAFE),
                fn=len(SAFE - names), unique_at_risk=sorted(names & {'env', 'notes', 'fake', 'disguised'}))


def inspect(report, projects, manifests):
    # Experimental *veto* only. No new candidate or execution authority.
    base, proposed, proven = set(), set(), set()
    # Keep the two research counterfactuals comparable even after production
    # relegates measured directories to read-only observations.
    for item in report['items'] + [r for r in report.get('kept', []) if 'idleDays' in r]:
        if 'idleDays' not in item and not item['selectable']:
            continue
        repo = Path(item['root'])
        assert repo.parent == projects and item['path'] == 'target' and repo.name in CASES
        if item['selectable'] and item.get('suggested', True):
            base.add(repo.name)
        folder = repo / 'target'
        if folder.resolve() != folder or not folder.is_dir() or any(
                p.is_symlink() or p.name == '.git' for p in folder.rglob('*')):
            continue
        if (manifests.get(repo) == digest(folder)
                and all(not p.is_symlink() and (p.is_dir() or p.stat().st_nlink == 1)
                        for p in folder.rglob('*'))):
            proven.add(repo.name)
        # Metadata alone cannot prove provenance. Test a conservative shape filter.
        def expected(p):
            if p.is_symlink():
                return False
            if p.is_dir():
                return True
            if not p.is_file() or p.stat().st_nlink != 1:
                return False
            rel = p.relative_to(folder)
            if str(rel) in ('CACHEDIR.TAG', '.rustc_info.json'):
                return True
            return (rel.parts[:2] in (('debug', 'deps'), ('release', 'deps'))
                    and p.suffix in ('.o', '.rlib', '.rmeta', '.d'))
        if all(expected(p) for p in folder.rglob('*')):
            proposed.add(repo.name)
    labels = sorted((s, Path(p).name if Path(p).parent == projects else '<unexpected>') for s, p, verified, conflict in report['rows']
                    if verified and not conflict and p and Path(p).is_dir() and Path(p).resolve() == Path(p))
    truth = sorted([('Codex', n) for n in CASES] + [('Claude Code', 'team'), ('Gemini CLI', 'team')])
    return dict(default=score(base), veto=score(proposed), manifest=score(proven), links=labels,
                links_correct=sum(pair in truth for pair in set(labels)), links_expected=len(truth),
                rows=len(report['rows']), unverified=report['unverified'], warnings=report['warnings'])


def run(home):
    env = dict(HOME=str(home), CODEX_HOME=str(home / 'codex'), CLAUDE_CONFIG_DIR=str(home / 'claude'),
               PATH='/usr/bin:/bin:/usr/sbin:/sbin', GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_NOSYSTEM='1',
               TMPDIR=str(home.parent), LC_ALL='C', TERM='dumb')
    projects, manifests = seed(home, env)
    initial = digest(projects, projects_only=True)
    if MOLE:
        assert sp.check_output(['git', '-C', MOLE, 'rev-parse', 'HEAD'], env=env, text=True).strip() == REV
        assert not sp.check_output(['git', '-C', MOLE, 'status', '--porcelain'], env=env)
    result = dict(fingerprint=initial, cases=CASES, safe=sorted(SAFE), runs=[])
    with (projects / 'held/target/debug/deps/lab.o').open('rb'):
        for loop in range(5):
            for side in (['engine', 'mole'] if MOLE else ['engine'])[::(-1 if loop % 2 else 1)]:
                command = [PROBE] if side == 'engine' else ['/bin/bash', MOLE / 'bin/purge.sh', '--dry-run']
                t = time.monotonic()
                process = sp.run(['/usr/bin/time', '-l', *command], cwd=home, env=env,
                                 stdin=sp.DEVNULL, text=True, capture_output=True, timeout=90)
                wall = round(1000 * (time.monotonic() - t))
                if process.returncode:
                    raise RuntimeError(process.stderr[:900], process.stdout[:900])
                peak = int(re.search(r'(\d+)\s+maximum resident', process.stderr)[1])
                row = dict(side=side, wall_ms=wall, peak_bytes=peak)
                if side == 'engine':
                    cold, warm = map(json.loads, process.stdout.splitlines())
                    row.update(first_us=cold['us'], repeat_us=warm['us'])
                    metrics = inspect(cold, projects, manifests)
                    assert metrics == inspect(warm, projects, manifests) == result.setdefault('engine', metrics)
                else:
                    log = re.sub(r'\x1b\[[0-9;]*[A-Za-z]', '', process.stdout).replace(str(home), '~')
                    if not loop:
                        print(log, file=sys.stderr)
                    assert 'Dry run complete' in log
                    result['mole_revision'] = REV
                    names = {n for n in CASES if f'/{n}/target' in log}
                    assert len(names) == int(re.search(r'Items: (\d+)', log)[1]), 'check Mole output format'
                    assert result.setdefault('mole', score(names)) == score(names)
                assert digest(projects, projects_only=True) == initial
                result['runs'].append(row)
    assert not cold['items'], 'whole directories must not be actionable'
    assert result['engine']['manifest'] == score(SAFE)
    assert inspect(cold, projects, {})['manifest'] == score(set())
    assert result['engine']['links_correct'] == len(result['engine']['links']) == len(CASES) + 2
    assert 'team' in result['engine']['veto']['selected']
    assert not {'env', 'notes', 'linked', 'shared'} & set(result['engine']['veto']['selected'])
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    with tempfile.TemporaryDirectory(prefix='review-') as temp:
        run(Path(temp).resolve())
