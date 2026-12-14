"""Paired embedded desktop binaries. No user profiles or fixture services."""
from pathlib import Path
import json, os, subprocess, sys, tempfile, time, uuid, statistics

def sample(binary):
    with tempfile.TemporaryDirectory(prefix="custodian-launch-") as folder:
        base=Path(folder).resolve()
        run=str(uuid.uuid4())
        env=dict(HOME=str(base),CUSTODIAN_RUN_ID=run,CODEX_HOME=str(base/'codex'),
                 CLAUDE_CONFIG_DIR=str(base/'claude'),PATH='/usr/bin:/bin:/usr/sbin:/sbin')
        locations=[p/'Library/Application Support/local.custodian.m1/runs'/run/'window-events.jsonl'
                   for p in (base,Path.home())]
        start=time.monotonic()
        process=subprocess.Popen([binary],cwd=base,env=env)
        try:
            while time.monotonic()-start<8 and process.poll() is None:
                for path in locations:
                    if path.is_file() and path.read_text().endswith("\n"):
                        event=json.loads(path.read_text().splitlines()[0])
                        if event["event"]!="opened" or event["pid"]!=process.pid:
                            raise RuntimeError("mismatched instance")
                        elapsed=(time.monotonic()-start)*1000
                        time.sleep(2)
                        rss,cpu=subprocess.check_output(["ps","-p",str(process.pid),"-o","rss=,%cpu="],text=True).split()
                        return [round(elapsed,1),round(int(rss)/1024,2),float(cpu)]
                time.sleep(.005)
            raise RuntimeError("window did not open in isolated profile")
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=10)

if __name__=="__main__":
    if len(sys.argv)!=3 or sys.platform!="darwin":
        sys.exit("usage on macOS: launch.py BEFORE_BINARY AFTER_BINARY")
    if any(Path(line).name.lower()=="custodian" for line in
           subprocess.check_output(["ps","-A","-o","comm="],text=True).splitlines() if line):
        sys.exit("closed test required; existing instance left untouched")
    pairs=[[],[]]
    for i in range(5):
        for n in (i%2,1-i%2):
            pairs[n].append(sample(Path(sys.argv[n+1]).resolve()))
    for label,runs in zip(["before","after"],pairs):
        print(label,json.dumps(dict(columns=["host_open_ms","rss_MiB_at_2s","cpu_percent_at_2s"],
            median=list(map(statistics.median,zip(*runs))),runs=runs)))
