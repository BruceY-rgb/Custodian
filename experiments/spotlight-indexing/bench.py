"""Measure an isolated, visible npm install. Never edit Search Privacy here."""
import collections
import hashlib
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import sys
import time
import uuid

REPO = Path(__file__).resolve().parents[2]
ROOT = Path.home() / 'CustodianSpotlightLab'
MODULES = ROOT / 'node_modules'
FILES = ('package.json', 'package-lock.json')
NAMES = ('mds', 'mds_stores', 'mdworker_shared')
ORDER = ('AB', 'BA', 'AB', 'BA', 'AB')
ENV = dict(os.environ, LC_ALL='C', npm_config_registry='https://registry.npmjs.org/')
ARGS = ['npm', 'ci', '--offline', '--ignore-scripts', '--no-audit', '--no-fund']


class Invalid(Exception):
    pass


def output(*cmd):
    return subprocess.check_output(cmd, env=ENV, text=True, timeout=15).strip()


def log(**row):
    print(json.dumps(row, sort_keys=True), flush=True)


def identity(p):
    if p.resolve(strict=True) != p or not p.is_dir() or p.stat().st_uid != os.getuid():
        raise RuntimeError('unsafe fixture path')
    return [p.stat().st_dev, p.stat().st_ino]


def fingerprint(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def validate():
    key = identity(ROOT)
    if not (ROOT / '.git').is_dir() or (ROOT / '.npmrc').exists():
        raise RuntimeError('not the isolated lab')
    for f in FILES:
        if (ROOT/f).is_symlink() or fingerprint(ROOT/f) != fingerprint(REPO/f):
            raise RuntimeError('manifest mismatch')
    return key


def prepare():
    ROOT.mkdir(mode=0o700)
    for f in FILES:
        shutil.copyfile(REPO/f, ROOT/f)
    subprocess.run(['git', 'init', '-q'], cwd=ROOT, check=True)
    subprocess.run(ARGS, cwd=ROOT, env=ENV, check=True)
    log(lab=validate(), dependencies=identity(MODULES))


def centis(value):
    pieces = value.split(':')
    if len(pieces) not in (2, 3):
        raise Invalid('bad cpu format')
    seconds = round(float(pieces[-1])*100)
    return seconds + 6000*int(pieces[-2]) + (360000*int(pieces[0]) if len(pieces)==3 else 0)


def snapshot():
    rows = {}
    for line in output('/bin/ps', '-axo', 'pid=,lstart=,time=,comm=').splitlines():
        fields = line.split(None, 7)
        if len(fields) != 8:
            continue
        name = fields[-1].rsplit('/', 1)[-1]
        if name in NAMES:
            key = (name, fields[0], ' '.join(fields[1:6]))
            if key in rows:
                raise Invalid('ambiguous pid')
            rows[key] = centis(fields[6])
    if not {'mds', 'mds_stores'} <= {k[0] for k in rows}:
        raise Invalid('missing counters')
    return rows


class Meter:
    def __init__(self, first):
        self.last = first.copy()
        self.total = dict.fromkeys(NAMES, 0)

    def add(self, current):
        for key, cpu in current.items():
            delta = cpu - self.last.get(key, 0)
            if delta < 0:
                raise Invalid('counter decreased')
            self.total[key[0]] += delta
            self.last[key] = cpu
        return sum(self.total.values())


def quiet():
    start = time.monotonic()
    points = collections.deque()
    meter = Meter(snapshot())
    while time.monotonic()-start < 600:
        t = time.monotonic()
        total = meter.add(snapshot())
        if points and t-points[-1][0] > 2:
            points.clear()
        points.append((t, total))
        while len(points) > 1 and t-points[1][0] >= 30:
            points.popleft()
        if t-points[0][0] >= 30 and total-points[0][1] <= 200:
            return (total-points[0][1])/100
        time.sleep(max(0, .5-(time.monotonic()-t)))
    raise Invalid('background busy')


def probe(mode):
    """Fresh text files, checked relative to the same parent in both modes."""
    identity(MODULES)
    suffix = uuid.uuid4().hex + '.txt'
    source = ROOT / ('CustodianSource' + suffix)
    dep = MODULES / ('CustodianDep' + suffix)
    for path in (source, dep):
        with path.open('x') as f:
            f.write('Custodian test ' + suffix)
    start = time.monotonic()
    while time.monotonic()-start < 600:
        hits = set(output('/usr/bin/mdfind', '-onlyin', str(ROOT),
                          'kMDItemFSName == "Custodian*' + suffix + '"c').splitlines())
        if str(source) in hits and (str(dep) in hits) == (mode == 'A'):
            if mode == 'A' or time.monotonic()-start >= 15:
                return round(time.monotonic()-start, 2)
        time.sleep(2)
    raise Invalid('probe mismatch')


def power():
    return output('/usr/bin/pmset','-g','batt').splitlines()[0].split("'")[1]


def sample(lab):
    if validate() != lab:
        raise RuntimeError('lab changed')
    before = identity(MODULES)
    meter = Meter(snapshot())
    start = last = time.monotonic()
    proc = subprocess.Popen(ARGS, cwd=ROOT, env=ENV, stdout=subprocess.DEVNULL)
    end = None
    gaps = []
    try:
        while True:
            if end is None:
                try:
                    if proc.wait(timeout=.5):
                        raise Invalid('install failed')
                    end = time.monotonic()
                except subprocess.TimeoutExpired:
                    if time.monotonic()-start > 120:
                        raise Invalid('install timed out')
            else:
                time.sleep(max(0, min(last+.5, end+75)-time.monotonic()))
            cpu = meter.add(snapshot())
            now = time.monotonic()
            gaps.append(now-last)
            if gaps[-1] > 2:
                raise Invalid('sampling gap')
            last = now
            if end is not None and now >= end+75:
                break
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait()
    return dict(cpu=cpu/100, processes={k:v/100 for k,v in meter.total.items()},
                install=round(end-start, 3), window=round(now-start, 3),
                samples=len(gaps), gap=round(max(gaps),3), before=before, after=identity(MODULES),
                files=sum(len(fs) for _, _, fs in os.walk(MODULES)))


def score(pairs):
    if len(pairs) != 5 or any(a <= 0 or b < 0 for a,b in pairs):
        raise Invalid('need five valid pairs with positive baselines')
    diffs = [round(a-b, 2) for a,b in pairs]
    ratios = [d/a for d,(a,b) in zip(diffs,pairs)]
    saved = statistics.median(diffs)
    ratio = statistics.median(ratios)
    wins = sum(d>0 for d in diffs)
    return dict(wins=wins, saved=saved, ratio=ratio, passed=wins>=4 and saved>=5 and ratio>=.2)


def manual(mode, change):
    if change:
        input('Confirm Search Privacy for lab node_modules only: '+mode+' (A included, B excluded). Enter: ')


def run_pair(number, order, lab, switch):
    pair = {}
    for mode in order:
        log(pair=number, mode=mode, stage='prepare')
        switch(mode, True)
        wait = probe(mode)
        idle = quiet()
        switch(mode, False)
        if power() != 'AC Power':
            raise Invalid('power changed')
        log(pair=number, mode=mode, stage='measuring', idle=idle, probe=wait)
        row = sample(lab)
        log(pair=number, mode=mode, stage='measured', **row)
        switch(mode, False)
        if power() != 'AC Power':
            raise Invalid('power changed')
        post = probe(mode)
        switch(mode, False)
        log(pair=number, mode=mode, stage='verified', post=post)
        if mode == 'A' and row['cpu'] <= 0:
            raise Invalid('zero baseline')
        pair[mode] = row
    if pair['A']['files'] != pair['B']['files']:
        raise Invalid('file count changed')
    return pair['A']['cpu'], pair['B']['cpu']


def run(switch=manual):
    lab = validate()
    if switch is manual and input('Verify new disposable lab; type its device:inode to proceed: ') != ':'.join(map(str, lab)):
        raise RuntimeError('fixture not confirmed')
    log(node=output('node','-v'),npm=output('npm','-v'),mac=output('sw_vers','-productVersion'),
        chip=output('sysctl','-n','machdep.cpu.brand_string'),power=power(),
        manifests={f:fingerprint(ROOT/f) for f in FILES})
    pairs = []
    retries = 2
    for i, order in enumerate(ORDER, 1):
        while True:
            try:
                pairs.append(run_pair(i, order, lab, switch))
                break
            except Invalid as e:
                log(invalid=str(e), pair=i)
                if not retries or str(e) == 'probe mismatch':
                    raise
                retries -= 1
    log(result=score(pairs), pairs=pairs)


if __name__ == '__main__':
    if sys.argv[1:] == ['prepare']:
        prepare()
    elif sys.argv[1:] == ['run']:
        try:
            run()
        finally:
            print('Restore only the lab exclusion in Search Privacy. Verify source and dependency search.')
    else:
        sys.exit('usage: bench.py prepare|run')
