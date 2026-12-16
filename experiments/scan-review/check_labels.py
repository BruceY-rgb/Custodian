"""These two fixtures must not be credited to either provenance or attribution."""
from pathlib import Path
import tempfile
from bench import digest, inspect, write

with tempfile.TemporaryDirectory() as tmp:
    d = Path(tmp).resolve()
    p = d / 'Projects'
    r = p / 'notes'
    t = r / 'target'
    a = t / 'debug/deps/lab.o'
    write(a, b'xnotes.md\0only copy')
    manifests = {r: digest(t)}
    a.write_bytes(b'x')
    (t / 'notes.md').write_bytes(b'only copy')
    wrong = d / 'other/notes'
    wrong.mkdir(parents=True)
    report = dict(items=[dict(selectable=True, root=str(r), path='target')],
                  rows=[('Codex', str(wrong), True, False)], unverified=0, warnings=[])
    x = inspect(report, p, manifests)
    print(x['manifest']['selected'], x['links_correct'])
    assert not x['manifest']['selected'] and not x['links_correct']

for link in (True, False):
    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp).resolve()
        p = d / 'Projects'
        r = p / 'solo'
        t = r / 'target'
        write(t / 'debug/deps/lab.o','x')
        manifests = {r: digest(t)}
        if link:
            moved = d / 'outside'
            t.rename(moved)
            t.symlink_to(moved, target_is_directory=True)
        else:
            write(t / '.git/config', 'only copy')
        report = dict(items=[dict(selectable=True, root=str(r), path='target')],
                      rows=[], unverified=0, warnings=[])
        x = inspect(report, p, manifests)
        print(x['manifest']['selected'], x['veto']['selected'])
        assert not x['manifest']['selected'] and not x['veto']['selected']
