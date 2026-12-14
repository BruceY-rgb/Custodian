"""Operator-driven desktop acceptance. The observer never invokes application IPC."""

import argparse
import ctypes
import hashlib
import json
import os
from pathlib import Path
import platform
import sqlite3
import subprocess
import sys
import time
import uuid


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def wait_for(description, read, seconds=300):
    print(description, flush=True)
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = read()
        if value:
            return value
        time.sleep(0.25)
    raise TimeoutError(description)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def volume_type(path):
    volume = ctypes.create_unicode_buffer(32768)
    fs = ctypes.create_unicode_buffer(256)
    kernel = ctypes.windll.kernel32
    if not kernel.GetVolumePathNameW(str(path), volume, len(volume)):
        raise ctypes.WinError()
    if not kernel.GetVolumeInformationW(
        volume.value, None, 0, None, None, None, fs, len(fs)
    ):
        raise ctypes.WinError()
    return fs.value


def native_services(services):
    # PID and port filters belong exclusively to this run's two generated services.
    query = """
    $ErrorActionPreference='Stop'
    $connections = @(Get-NetTCPConnection -State Listen)
    $observations = foreach ($item in (ConvertFrom-Json $env:CUSTODIAN_OBSERVE)) {
      $p = Get-Process -Id $item.pid -ErrorAction SilentlyContinue
      $birth = if ($p) { $p.StartTime.ToUniversalTime().ToFileTimeUtc().ToString() }
      $owners = @($connections | Where-Object { $_.LocalPort -eq $item.port -and $_.LocalAddress -in '127.0.0.1','0.0.0.0' } | Select-Object -Expand OwningProcess -Unique)
      [pscustomobject]@{role=$item.id;pid=$item.pid;created=$birth;port=$item.port;owners=$owners}
    }
    ConvertTo-Json -InputObject @($observations) -Compress
    """
    env = dict(os.environ, CUSTODIAN_OBSERVE=json.dumps(services))
    text = subprocess.check_output(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", query], env=env
    )
    return {item["role"]: item for item in json.loads(text)}


def main(executable, storage_medium):
    require(sys.platform == "win32", "Native Windows is required")
    require(
        not ctypes.windll.shell32.IsUserAnAdmin(),
        "Use an ordinary, non-elevated user account",
    )
    run = str(uuid.uuid4())
    base = Path(os.environ["LOCALAPPDATA"]) / "local.custodian.m1" / "runs" / run
    db_file = base / "custodian.sqlite3"
    require(not base.exists(), "Run must start with an unused UUID")
    print("请先从托盘退出其他 Custodian 实例。", flush=True)
    app = subprocess.Popen(
        [str(executable.resolve())], env=dict(os.environ, CUSTODIAN_RUN_ID=run)
    )
    wait_for("等待本轮桌面进程创建 SQLite…", lambda: db_file.is_file(), 40)
    require(volume_type(base) == "NTFS", "Isolated data root must be on NTFS")
    db = sqlite3.connect(db_file.resolve().as_uri() + "?mode=ro", uri=True)
    db.row_factory = sqlite3.Row
    wait_for(
        "等待数据库建表…",
        lambda: db.execute(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='settings'"
        ).fetchone(),
        15,
    )
    output = base / "acceptance.json"
    report = {
        "run": run,
        "desktopPid": app.pid,
        "platform": platform.platform(),
        "elevated": False,
        "filesystem": volume_type(base),
        "executableSha256": digest(executable),
        "root": str(base),
        "evidence": {},
    }

    def save():
        output.write_text(
            json.dumps(report, ensure_ascii=False, indent=2), encoding="utf-8"
        )

    def record(k, v):
        report["evidence"][k] = v
        save()

    def record_ui_observation(key, prompt):
        observed = input(prompt + " 输入 y 表示已观察到，输入 n 表示未观察到：").strip().lower() == "y"
        record(key, {"operatorObserved": observed, "atMs": int(time.time() * 1000)})
        require(observed, prompt)

    def receipts():
        return [dict(row) for row in db.execute("""
            SELECT j.item,j.action,b.rule,b.due,r.status,r.reason,r.at,r.evidence,r.token,j.batch
            FROM receipts r JOIN jobs j ON j.id=r.id JOIN batches b ON b.id=j.batch
            ORDER BY r.rowid""")]

    def next_receipt(n):
        rows = receipts()
        return rows if len(rows) >= n else None

    def window_events():
        return [
            json.loads(x)
            for x in (base / "window-events.jsonl")
            .read_text(encoding="utf-8")
            .splitlines()
        ]

    try:
        row = wait_for(
            "1. 首次配置 → 自定义检查范围 → 只选择隔离样例 → 开始扫描，先等待观察器保存初态。",
            lambda: db.execute(
                "SELECT value FROM settings WHERE key='fixture'"
            ).fetchone(),
        )
        root = base / "fixtures" / row[0]
        paths = {
            "cache-a": root / "A/cache.bin",
            "cache-b": root / "B/cache.bin",
            "keep": root / "A/keep.txt",
        }
        originals = {key: digest(path) for key, path in paths.items()}
        record(
            "initialFiles",
            {k: {"path": str(paths[k]), "sha256": v} for k, v in originals.items()},
        )
        first = wait_for(
            "会话清单 → 来源 A → 只勾选缓存 → 预览 → 确认。请等观察器提示后再恢复。",
            lambda: next_receipt(1),
        )[0]
        require(
            (first["item"], first["status"], first["rule"])
            == ("cache-a", "recycled", None),
            "unexpected recycle receipt",
        )
        require(not paths["cache-a"].exists(), "selected file still present")
        op = json.loads(first["evidence"])["operation"]
        locator = json.loads(first["token"])
        require(
            locator["pidl"]
            and digest(Path(locator["location"])) == originals["cache-a"],
            "recycle entry missing or content differs",
        )
        require(
            all(digest(paths[k]) == originals[k] for k in ["cache-b", "keep"]),
            "bystander changed",
        )
        require(
            all(
                isinstance(op[k], int)
                for k in [
                    "sameVolumeFreeBytesBefore",
                    "sameVolumeFreeBytesAfter",
                    "sampleBeforeMs",
                    "sampleAfterMs",
                ]
            ),
            "missing volume samples",
        )
        require(
            op["observedNetBytes"]
            == op["sameVolumeFreeBytesAfter"] - op["sameVolumeFreeBytesBefore"]
            and op["attributableReleasedBytes"] is None,
            "release accounting mismatch",
        )
        record("recycle", op)
        record_ui_observation(
            "explorerSelection",
            "扫描报告 → 逐项回执 → 在回收站定位。资源管理器是否选中了本轮来源 A 的缓存？",
        )
        second = wait_for(
            "扫描报告 → 逐项回执 → 恢复到原路径。",
            lambda: next_receipt(2),
        )[1]
        require(
            second["status"] == "restored" and second["item"] == "cache-a",
            "no successful restore receipt",
        )
        require(
            all(digest(p) == originals[k] for k, p in paths.items()),
            "restored paths/hashes differ",
        )
        record("restored", {k: digest(p) for k, p in paths.items()})
        service_rows = wait_for(
            "2. 监控设置 → 打开运行服务 → 启动测试服务，等观察器采集两者的身份与端口。",
            lambda: list(db.execute("SELECT data FROM services")),
        )
        services = [json.loads(s[0]) for s in service_rows]
        before = native_services(services)
        require(set(before) == {"target", "control"}, "two services required")
        for ref in services:
            obs = before[ref["id"]]
            require(
                obs["created"] == ref["started"] and obs["owners"] == [ref["pid"]],
                "native identity mismatch",
            )
        record("servicesBefore", before)
        stop = wait_for(
            "只勾选目标服务 → 预览 → 确认。保持对照服务运行，等待 30 秒复查。",
            lambda: next_receipt(3),
        )[2]
        require(
            stop["action"] == "stop"
            and stop["item"] == "target"
            and stop["status"] == "stopped",
            "target was not stopped",
        )
        op = json.loads(stop["evidence"])["operation"]
        require(
            op["firstCheckMs"] <= 10000
            and op["processExitedWithin10s"]
            and op["lateCheckMs"] >= 30000,
            "10 s or 30 s observation missing",
        )
        require(
            not op["firstCheck"]["originalAlive"]
            and op["firstCheck"]["listenerPids"] == []
            and not op["restarted"]
            and op["lateCheck"]["listenerPids"] == [],
            "early/late observations disagree",
        )
        after = native_services(services)
        require(
            after["target"]["created"] != before["target"]["created"]
            and after["target"]["owners"] == [],
            "original service or listener survived",
        )
        require(after["control"] == before["control"], "control identity/port changed")
        require(
            all(digest(p) == originals[k] for k, p in paths.items()),
            "service action changed files",
        )
        record("servicesAfter", after)
        wait_for(
            "3. 监控设置 → 后台规则 → 启用后台，延时设为 90 秒，授权 A、B 缓存排队。",
            lambda: db.execute(
                "SELECT id FROM batches WHERE rule IS NOT NULL"
            ).fetchone(),
        )
        print(
            "先关闭窗口，从托盘重开并停用 A，再次关闭窗口，直到观察器提示重开。",
            flush=True,
        )
        rule_rows = wait_for("等待两条后台回执…", lambda: next_receipt(5))[3:]
        require(
            len(rule_rows) == 2
            and len({r["batch"] for r in rule_rows}) == 1
            and all(r["rule"] == "m1-cache" for r in rule_rows),
            "rule receipt count/identity mismatch",
        )
        by_item = {r["item"]: r for r in rule_rows}
        require(
            by_item["cache-a"]["status"] == "skipped"
            and by_item["cache-a"]["reason"] == "来源已停用",
            "revoked source executed",
        )
        require(
            by_item["cache-b"]["status"] == "recycled"
            and not paths["cache-b"].exists(),
            "authorized B was not recycled",
        )
        require(
            digest(paths["cache-a"]) == originals["cache-a"]
            and digest(paths["keep"]) == originals["keep"],
            "A or pinned file changed",
        )
        require(
            digest(Path(json.loads(by_item["cache-b"]["token"])["location"]))
            == originals["cache-b"],
            "B recycle item hash mismatch",
        )
        events = window_events()
        require(
            app.poll() is None and all(e["pid"] == app.pid for e in events),
            "关窗期间原后台进程已变更",
        )
        require(all(r["due"] <= r["at"] for r in rule_rows), "规则提前执行")
        require(
            [e["event"] for e in events][-4:]
            == ["opened", "destroyed", "opened", "destroyed"],
            "missing two close/reopen intervals",
        )
        operation = json.loads(by_item["cache-b"]["evidence"])["operation"]
        require(
            max(events[-1]["at"], by_item["cache-b"]["due"])
            <= operation["sampleBeforeMs"]
            <= operation["sampleAfterMs"]
            <= by_item["cache-b"]["at"],
            "B recycle call outside the second closed-window interval",
        )
        for receipt in rule_rows:
            prior = [e for e in events if e["at"] <= receipt["at"]]
            require(
                prior and prior[-1]["event"] == "destroyed",
                "receipt written with open window",
            )
        record("ruleClosed", {"receipts": rule_rows, "windowEvents": events})
        wait_for(
            "从托盘重开，在扫描报告的逐项回执区核对同一规则的两条回执，然后重新启用 A，暂不点击复核。",
            lambda: db.execute(
                "SELECT enabled AND review FROM sources WHERE id='A'"
            ).fetchone()[0],
        )
        require(window_events()[-1]["event"] == "opened", "no reopened desktop window")
        record("reviewRequiredAfterReenable", True)
        record_ui_observation(
            "reopenedReceiptView",
            "重开后的回执页是否同时显示同一规则的 A「来源已停用」和 B「已移入回收站」？",
        )
        wait_for(
            "4. 监控设置 → 资源开销 → 准备 100,000 个文件 → 开始测量。出现等待关窗提示后关闭窗口。",
            lambda: list(base.glob("baselines/*/report.json")),
            1800,
        )
        path = next(base.glob("baselines/*/report.json"))
        perf = json.loads(path.read_text(encoding="utf-8"))
        require(perf["status"] == "complete", str(perf))
        e = perf["evidence"]
        require(
            len(e["scans"]) == 2
            and all(s["count"] == 100000 for s in e["scans"])
            and e["scans"][0]["fingerprint"] == e["scans"][1]["fingerprint"],
            "baseline population mismatch",
        )
        require(
            e["environment"]["filesystem"] == "NTFS"
            and e["environment"]["appSha256"].lower() == report["executableSha256"],
            "baseline build/volume mismatch",
        )
        media = e["environment"].get("media")
        if not media or any(
            str(m).lower() in {"unspecified", "unknown", "0"} for m in media
        ):
            require(
                storage_medium,
                "Windows 未报告介质，复跑时用 --storage-medium 记录已核对的卷介质",
            )
            record("operatorVerifiedStorageMedium", storage_medium)
        raw = [
            json.loads(x)
            for x in (path.parent / "working-sets.jsonl")
            .read_text(encoding="utf-8")
            .splitlines()
        ]
        require(
            all(
                sum(p["privateWorkingSetBytes"] for p in r["processes"])
                == r["totalBytes"]
                for r in raw
            ),
            "working set aggregation mismatch",
        )
        require(
            e["workingSet"]["idleMedianBytes"] > 0
            and e["workingSet"]["lastIdleSample"]["windowOpen"] is False,
            "no stable idle sample",
        )
        for phase, field in [("first", "firstPeak"), ("rescan", "rescanPeak")]:
            samples = [
                r
                for r in raw
                if r["phase"] == phase and r["windowOpen"] and len(r["processes"]) > 1
            ]
            require(
                samples
                and max(r["totalBytes"] for r in samples)
                == e["workingSet"][field]["totalBytes"],
                "peak/trace mismatch",
            )
        record("performance", str(path))
        report["result"] = "PASS"
    except Exception as error:
        report.update(result="ISSUES", error=str(error))
        raise
    finally:
        db.close()
        save()
        print(output, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument(
        "--storage-medium",
        help="Operator-verified storage medium if Windows reports Unknown",
    )
    args = parser.parse_args()
    main(args.executable, args.storage_medium)
