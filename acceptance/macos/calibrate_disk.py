"""Calibrate Custodian's project disk numbers against `du`, and list regenerable folders it never offers.

usage: calibrate_disk.py DISK_JSONL ROOTS_TXT
DISK_JSONL is the output of `disk_probe ROOT...`. Only aggregate numbers are printed; paths stay local.
`du -sk` is the independent reference: it also counts allocated 512-byte blocks and each hard link once.
"""
import json, os, subprocess, sys, collections, time

REGEN = {'node_modules', 'target', 'dist', 'build', 'out', '.next', '.nuxt', '.turbo', '.parcel-cache', '.cache',
         'coverage', '.pytest_cache', '.mypy_cache', '.ruff_cache', '__pycache__', '.venv', 'venv', '.tox',
         '.gradle', 'Pods', 'DerivedData', '.svelte-kit', '.angular', '.expo', '.vite'}
OFFERED_KINDS = {'发布包', '编译缓存'}  # the only top-level kinds the inventory can mark selectable

def du(path):
    r = subprocess.run(['du', '-sk', path], capture_output=True, text=True)
    return int(r.stdout.split()[0]) * 1024 if r.stdout else None

def newest(path, budget=20000):
    """Newest mtime among the folder and its first entries (bounded; enough to tell idle from active)."""
    best = os.lstat(path).st_mtime
    stack = [path]
    while stack and budget > 0:
        try:
            with os.scandir(stack.pop()) as it:
                for e in it:
                    budget -= 1
                    best = max(best, e.stat(follow_symlinks=False).st_mtime)
                    if e.is_dir(follow_symlinks=False) and budget > 0:
                        stack.append(e.path)
        except OSError:
            pass
    return best

def walk(root, limit=4):
    """Regenerable folders at any depth <= limit, not descending into them or .git."""
    found = []
    def go(p, d):
        try:
            names = os.listdir(p)
        except OSError:
            return
        for n in names:
            q = os.path.join(p, n)
            if n == '.git' or os.path.islink(q) or not os.path.isdir(q):
                continue
            if n in REGEN:
                found.append(q)
            elif d < limit:
                go(q, d + 1)
    go(root, 1)
    return found

def main():
    rows = [json.loads(l) for l in open(sys.argv[1])]
    sizes = []                       # (engine, du) per top-level item
    totals = []
    stats = collections.Counter()
    gap = collections.defaultdict(lambda: [0, 0])   # class -> [count, bytes]
    names = collections.Counter()
    for d in rows:
        if 'error' in d:
            continue
        root = d['root']
        by_name = {i['path']: i for i in d['items']}
        total_du = du(root)
        totals.append((d['bytes'], total_du, d['warnings']))
        for item in d['items']:
            p = os.path.join(root, item['path'])
            if os.path.exists(p) and not os.path.islink(p):
                ref = du(p)
                if ref is not None:
                    sizes.append((item['bytes'], ref, item['path']))
        for q in walk(root):
            rel = os.path.relpath(q, root)
            size = du(q) or 0
            top = by_name.get(rel)
            if top is None:
                cls = 'nested or unlisted (never inspected)'
            elif top['selectable']:
                cls = 'offered'
            else:
                cls = 'listed, kept: ' + top['reason'][:24]
            gap[cls][0] += 1
            gap[cls][1] += size
            # Independent evidence that deleting it would be safe in principle: git ignores it and
            # nothing inside changed for 7 days. Reported as a ceiling on what was missed, not a verdict.
            ignored = subprocess.run(['git', '-C', root, 'check-ignore', '-q', rel]).returncode == 0
            idle = time.time() - newest(q) > 7 * 86400
            if cls != 'offered' and ignored and idle:
                safe = gap['  ceiling: git-ignored and idle > 7 days (both classes)']
                safe[0] += 1
                safe[1] += size
                names[os.path.basename(q)] += size
    print('== top-level items: engine bytes vs du -sk')
    exact = sum(1 for e, r, _ in sizes if e == r)
    worst = max(((abs(e - r) / max(r, 1), p) for e, r, p in sizes if r > 1 << 20), default=(0, ''))
    print(f'items {len(sizes)}, identical {exact}; worst relative error on items >1 MiB: {worst[0]:.2%}')
    print('== project totals: engine vs du -sk (engine skips symlinks and stays on one device)')
    for e, r, w in totals:
        print(f'  engine {e/2**20:9.1f} MiB   du {(r or 0)/2**20:9.1f} MiB   diff {((e-(r or 0))/max(r or 1,1)):+.2%}')
    print('== regenerable folders found on disk (depth <= 4) by how Custodian treats them')
    for k, (n, b) in sorted(gap.items(), key=lambda x: -x[1][1]):
        print(f'  {k:55} n={n:3} {b/2**20:9.1f} MiB')
    print('== ceiling by folder name (MiB)', {k: round(v / 2**20) for k, v in names.most_common(8)})

main()
