"""Paired, alternating measurement of Custodian's own monitoring cost and attribution accuracy.

usage: monitor_bench.py LABEL BASE_PROBE [NEW_PROBE] [--runs N]
Probes are the release examples `chain_probe` (history scan -> process sample -> store) built from
crates/platform. Fixture agents are copies of /bin/sleep named `claude`/`codex` started in a temporary
project, so no real agent, chat content or private data is read or modified.
Raw per-run results go to docs/evidence/perf/LABEL.json.
"""
import json, os, shutil, signal, statistics as st, subprocess, sys, tempfile, time
from pathlib import Path

root = Path(__file__).resolve().parents[2]
runs = int(sys.argv[sys.argv.index('--runs') + 1]) if '--runs' in sys.argv else 7
args = [a for i, a in enumerate(sys.argv[1:], 1) if a != '--runs' and sys.argv[i - 1] != '--runs']
label, sides = args[0], dict(zip('AB', args[1:3]))
env = dict(os.environ)

def spawn_agents(tmp, names):
    procs = []
    for i, name in enumerate(names):
        exe = tmp / f'{name}-{i}' / name
        exe.parent.mkdir()
        shutil.copy('/bin/sleep', exe)
        subprocess.run(['codesign', '-s', '-', '-f', str(exe)], check=True, capture_output=True)  # a moved Apple binary is otherwise killed
        cwd = tmp / f'project-{i}'
        cwd.mkdir(exist_ok=True)
        procs.append(subprocess.Popen([str(exe), '600'], cwd=cwd))
    time.sleep(0.5)
    assert all(p.poll() is None for p in procs), 'fixture agent died'
    return procs

def probe(exe, iterations=3):
    """Run one probe process. CPU and RSS include waited-for children (git) via time -l."""
    t0 = time.time()
    r = subprocess.run(['/usr/bin/time', '-l', exe, str(iterations)], capture_output=True, text=True, env=env)
    wall = time.time() - t0
    rows = [json.loads(l) for l in r.stdout.splitlines() if l.startswith('{')]
    import re
    cpu = sum(map(float, re.search(r'([0-9.]+) user\s+([0-9.]+) sys', r.stderr).groups()))
    peak = int(re.search(r'(\d+)\s+maximum resident', r.stderr)[1]) / 1048576
    return dict(rows=rows, process_wall_s=wall, cpu_s=cpu, peak_mib=round(peak, 1), rc=r.returncode)

def main():
    scenarios = {'S0_no_fixture': [], 'S1_one_agent': ['claude'], 'S2_four_agents': ['claude', 'claude', 'codex', 'claude']}
    result = dict(label=label, runs=runs, uptime=subprocess.getoutput('uptime'), scenarios={}, accuracy=[])
    with tempfile.TemporaryDirectory(prefix='custodian-monitor-') as d:
        tmp = Path(d)
        for name, agents in scenarios.items():
            (tmp / name).mkdir()
            procs = spawn_agents(tmp / name, agents)
            try:
                per = {s: [] for s in sides}
                for r in range(runs):            # A,B,A,B... so drift hits both sides equally
                    for s, exe in sides.items():
                        per[s].append(probe(exe))
                result['scenarios'][name] = per
                pids = {p.pid for p in procs}
                # accuracy: every fixture pid appears exactly once in the sampled readings
                for s, exe in sides.items():
                    last = per[s][-1]['rows'][-1]
                    found = last['agent_pids']
                    result['accuracy'].append(dict(scenario=name, side=s, expected=len(pids),
                        found=len(pids & set(found)), duplicates=len(found) - len(set(found)),
                        git_hash=last['git_hash']))
            finally:
                for p in procs:
                    p.send_signal(signal.SIGTERM)
                for p in procs:
                    p.wait()
        # exit: a stopped agent must not be reported by the next sample
        (tmp / 'exit').mkdir()
        procs = spawn_agents(tmp / 'exit', ['claude'])
        pid = procs[0].pid
        assert procs[0].poll() is None
        procs[0].kill(); procs[0].wait()
        for s, exe in sides.items():
            rows = probe(exe, 1)['rows']
            result['accuracy'].append(dict(scenario='S3_exit', side=s, exited_pid_reported=pid in rows[-1]['agent_pids']))
    out = root / 'docs/evidence/perf'
    out.mkdir(parents=True, exist_ok=True)
    (out / f'{label}.json').write_text(json.dumps(result, indent=1))
    for name, per in result['scenarios'].items():
        for s, rs in per.items():
            it = [x for r in rs for x in r['rows'][1:]]   # skip each process's cold first scan
            fmt = lambda k: f"{st.median(x[k] for x in it)/1000:.0f} ms [{min(x[k] for x in it)/1000:.0f}-{max(x[k] for x in it)/1000:.0f}]"
            print(f"{name:16} {s} scan_wall {fmt('scan_total_us')} | history {fmt('history_us')} | process+store {fmt('process_and_store_us')} | "
                  f"cpu(incl. git) {st.median(r['cpu_s'] for r in rs):.2f}s | peak {st.median(r['peak_mib'] for r in rs):.0f} MiB | errors {sum(r['rc']!=0 for r in rs)}")
    for a in result['accuracy']:
        print(a)

main()
