//! Docker Desktop inventory and scoped BuildKit actions. No file plan handles.
mod buildkit;
mod http;
mod reader;
mod report;
mod strict;
mod trust;
use http::Query;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, String>;

pub fn available() -> bool {
    std::env::home_dir().is_some_and(|home| {
        home.join(".docker").is_dir() || home.join("Library/Containers/com.docker.docker").is_dir()
    })
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn negotiate(v: &Value) -> Option<u32> {
    let minor = |s: &Value| s.as_str()?.strip_prefix("1.")?.parse::<u32>().ok();
    let min = minor(&v["MinAPIVersion"])?;
    let max = minor(&v["ApiVersion"])?;
    [56, 52, 51].into_iter().find(|m| (min..=max).contains(m))
}
fn engine_key(info: &Value) -> Result<String> {
    let id = info["ID"]
        .as_str()
        .filter(|v| !v.trim().is_empty())
        .ok_or("未能核实 Docker 引擎")?;
    Ok(format!("{:x}", Sha256::digest(id)))
}

pub fn scan(cancelled: &dyn Fn() -> bool) -> Result<Value> {
    scan_snapshot(cancelled).map(|v| v.0)
}

pub fn scan_snapshot(cancelled: &dyn Fn() -> bool) -> Result<(Value, Snapshot)> {
    let start = Instant::now();
    let started = now();
    let stop = || cancelled() || start.elapsed() >= Duration::from_secs(60);
    const STOP: &str = "Docker 扫描超时或已取消，请重新扫描。";
    const CHANGE: &str = "Docker 引擎已变化，请重新扫描。";
    if stop() {
        return Err(STOP.into());
    }
    let endpoint = trust::Endpoint::current()?;
    let mut stream = endpoint.connect()?;
    let version = http::get(&mut stream, 0, Query::Version, &stop)?;
    let minor = negotiate(&version).ok_or("本机 Docker API 版本暂不支持")?;
    let key = engine_key(&http::get(&mut stream, minor, Query::Info, &stop)?)?;
    let connect = || endpoint.connect();
    let mut reader = reader::Reader {
        socket: Some(stream),
        connect: &connect,
        key: &key,
        minor,
        stop: &stop,
        notices: Vec::new(),
        retries_left: 2,
    };
    let usage = reader.get(Query::Usage)?;
    let containers = reader.get(Query::Containers)?;
    let dangling = reader.get(Query::Dangling)?;
    let mut finishes = HashMap::new();
    for row in containers.as_array().into_iter().flatten() {
        if row["State"] != "exited" {
            continue;
        }
        let Some(id) = row["Id"].as_str() else {
            continue;
        };
        if finishes.contains_key(id) {
            continue;
        }
        let detail = reader.get(Query::Container(id))?;
        if detail["Id"] == id
            && detail["State"]["Status"] == "exited"
            && detail["State"]
                .get("Running")
                .is_none_or(|value| value == false)
        {
            if let Some(t) = detail["State"]["FinishedAt"].as_str() {
                finishes.insert(id.to_owned(), t.to_owned());
            }
        }
    }
    let inventory = buildkit::read(&endpoint, minor, &key, &stop).ok();
    let mut groups = report::summarize(
        minor,
        started,
        &usage,
        &containers,
        &dangling,
        &finishes,
        inventory.as_ref().map(|v| v.rows.as_slice()),
    );
    for row in groups[0]["rows"].as_array_mut().unwrap() {
        if row["tagged"] == true && row["tagCount"].as_u64().unwrap_or_default() > 1 {
            let id = row["key"]
                .as_str()
                .and_then(|k| k.strip_prefix("images:"))
                .ok_or(CHANGE)?;
            let detail = reader.get(Query::Image(id))?;
            if report::reconcile_aliases(row, &detail).is_none() {
                row["tagged"] = false.into();
                row["state"] = "unknown".into();
                row["reason"] = "镜像标签或摘要未核实".into();
            }
        }
    }
    let disk = endpoint.disk_bytes();
    if engine_key(&reader.get(Query::Info)?)? != key {
        return Err(CHANGE.into());
    }
    endpoint.verify()?;
    if stop() {
        return Err(STOP.into());
    }
    if inventory.is_none() && groups[3]["rows"].as_array().is_some_and(|r| !r.is_empty()) {
        reader
            .notices
            .push("BuildKit 未返回可核实的记录，构建缓存仅供查看。请稍后重新扫描。".into());
    }
    let notice = (!reader.notices.is_empty()).then(|| reader.notices.join(" "));
    let snapshot = Snapshot::new(endpoint, minor, key.clone(), &mut groups, inventory);
    Ok((
        json!({"startedAt":started,"finishedAt":now(),"version":format!("1.{minor}"),
        "engineKey":key,"notice":notice,"diskBytes":disk,"groups":groups}),
        snapshot,
    ))
}

mod action;
pub use action::{execute, Candidate, Snapshot};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_interval_and_cancellation() {
        assert_eq!(
            negotiate(&json!({"MinAPIVersion":"1.41","ApiVersion":"1.55"})),
            Some(52)
        );
        assert_eq!(
            negotiate(&json!({"MinAPIVersion":"1.53","ApiVersion":"1.55"})),
            None
        );
        assert!(negotiate(&json!({"ApiVersion":"1.52"})).is_none());
        assert!(scan(&|| true).unwrap_err().contains("取消"));
    }
}
