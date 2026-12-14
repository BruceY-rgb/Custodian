"""Materialize only the prototype's synthetic catalog, outside the model workspace."""
import json
import os
import re
import subprocess
import sys


def make_resources(page, root):
    catalog = json.loads(re.search(r'<script type="application/json" id="resourceCatalog">(.*?)</script>',
                                   page, re.S)[1])
    resources = {}
    for session, rows in catalog.items():
        for relative, entries in rows.items():
            target = root / session / relative
            directory = relative.endswith("/")
            if directory:
                target.mkdir(parents=True, exist_ok=True)
            for name, _, excerpt in entries:
                child = target / name if name else target
                child.parent.mkdir(parents=True, exist_ok=True)
                child.write_text(excerpt or "", encoding="utf-8")
            resources[(session, relative)] = (target, directory)
    return resources


def reveal(target, directory):
    if target.resolve(strict=True) != target or (directory and not target.is_dir()) or (
            not directory and not target.is_file()):
        raise OSError("resource moved")
    if sys.platform == "darwin":
        args = ["open", "-a", "Finder", str(target)] if directory else ["open", "-R", str(target)]
        subprocess.run(args, check=True, timeout=8, capture_output=True)
    elif sys.platform == "win32":
        if directory:
            os.startfile(str(target), "explore")
        else:
            explorer = os.path.join(os.environ["SystemRoot"], "explorer.exe")
            subprocess.Popen(f'"{explorer}" /select,"{target}"', executable=explorer)
    else:
        raise NotImplementedError
