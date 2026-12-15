//! What the automatic cleanup scan offers, summarised without paths: kind, count, allocated bytes, selectable.
//! usage: recs_probe  (scans Codex, Claude Code and Gemini CLI; read-only)
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use serde_json::Value;
use std::sync::Arc;

fn main() {
    let dir = std::env::temp_dir().join(format!("custodian-recs-{}", std::process::id()));
    let mut e = Engine::open(&dir, Arc::new(NativePlatform::default())).unwrap();
    let w = e
        .scan_workspace(vec!["Codex".into(), "Claude Code".into(), "Gemini CLI".into()])
        .unwrap();
    let plan = e.scan_recommendations(&w["scans"][0], &|| Ok(())).unwrap();
    let mut keys: Vec<_> = plan.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    println!("keys {keys:?}");
    let mut kinds = std::collections::BTreeMap::<String, (u64, u64, u64)>::new();
    for list in ["items", "recommendations", "candidates"] {
        for it in plan[list].as_array().into_iter().flatten() {
            let k = it["kind"].as_str().unwrap_or("?").to_owned();
            let e = kinds.entry(format!("{list}/{k}")).or_default();
            e.0 += 1;
            e.1 += it["bytes"].as_u64().unwrap_or(0);
            e.2 += (it["selectable"] == true) as u64;
        }
    }
    for (k, (n, b, s)) in kinds {
        println!("{k}: n={n} bytes={b} selectable={s}");
    }
    for list in ["retained", "protected", "projects"] {
        let a = plan[list].as_array();
        println!("{list}: n={} sample_keys={:?}", a.map_or(0, Vec::len), a.and_then(|a| a.first()).and_then(Value::as_object).map(|o| o.keys().cloned().collect::<Vec<_>>()));
    }
    let mut why = std::collections::BTreeMap::<String, u64>::new();
    for it in plan["retained"].as_array().into_iter().flatten() {
        *why.entry(format!("{} | {}", it["kind"].as_str().unwrap_or("?"), it["reason"].as_str().unwrap_or("?"))).or_default() += 1;
    }
    for (k, n) in why {
        println!("retained {n}x {k}");
    }
    if std::env::var_os("RECS_LIST").is_some() {
        for it in plan["items"].as_array().into_iter().flatten() {
            println!("OFFER {} | {} | {} MiB | idle {} | {}", it["kind"], it["root"], it["bytes"].as_u64().unwrap_or(0) >> 20, it["idleDays"], it["path"]);
        }
    }
    let observed = plan["observed"].as_array().map_or(0, Vec::len);
    let mut ok = std::collections::BTreeMap::<String, u64>::new();
    for it in plan["observed"].as_array().into_iter().flatten() {
        *ok.entry(it["kind"].as_str().unwrap_or("?").to_owned()).or_default() += 1;
    }
    println!("observed={observed} {ok:?}");
    println!("warnings={}", plan["warnings"]);
    println!("totals {}", serde_json::json!({"bytes":plan["bytes"],"selectedBytes":plan["selectedBytes"],"reclaimable":plan["reclaimable"]}));
    let _ = std::fs::remove_dir_all(&dir);
}
