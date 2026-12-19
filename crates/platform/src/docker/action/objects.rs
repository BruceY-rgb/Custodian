use super::{scan_snapshot, skipped, Snapshot};
use crate::docker::{
    engine_key,
    http::{self, Failure, Query},
    report, Result,
};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    os::unix::net::UnixStream,
};

fn keys(groups: &Value) -> Option<HashSet<&str>> {
    let mut result = HashSet::new();
    for kind in ["images", "containers", "volumes"] {
        let group = groups.as_array()?.iter().find(|g| g["kind"] == kind)?;
        if !group["warning"].is_null() {
            return None;
        }
        for row in group["rows"].as_array()? {
            if !result.insert(row["key"].as_str()?) {
                return None;
            }
        }
    }
    Some(result)
}

fn policy(kind: &str, row: &Value) -> Option<&'static str> {
    if row["state"] == "unknown" || row["bytes"].as_u64().is_none() {
        return None;
    }
    let refs = row["refKeys"].as_array()?;
    match kind {
        "containers"
            if row["containerState"] == "exited"
                && row["at"].is_i64()
                && row["finishedAt"].is_string()
                && refs
                    .iter()
                    .any(|r| r.as_str().is_some_and(|s| s.starts_with("images:"))) =>
        {
            Some("manual")
        }
        "images" if row["refs"] == 0 && refs.is_empty() && row["unreferenced"] == true => {
            if row["dangling"] == true
                && row["state"] == "review"
                && row["multiPlatform"] == false
                && row["aliases"].as_array()?.is_empty()
                && row["uniqueBytes"].as_u64().is_some()
            {
                Some("recommended")
            } else if row["tagged"] == true && !row["aliases"].as_array()?.is_empty() {
                Some("manual")
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(super) fn candidates(groups: &mut Value) -> HashMap<String, Value> {
    let mut targets = HashMap::new();
    if keys(groups).is_none() {
        return targets;
    }
    for group in groups.as_array_mut().unwrap() {
        let kind = group["kind"].as_str().unwrap_or_default().to_owned();
        if !matches!(kind.as_str(), "containers" | "images") {
            continue;
        }
        for row in group["rows"].as_array_mut().unwrap() {
            if let Some(action) = policy(&kind, row) {
                row["deletion"] = json!(action);
                targets.insert(row["key"].as_str().unwrap().to_owned(), row.clone());
            }
        }
    }
    targets
}

fn unchanged(row: &Value, detail: &Value) -> bool {
    let Some((kind, id)) = row["key"].as_str().and_then(|s| s.split_once(':')) else {
        return false;
    };
    if detail["Id"] != id {
        return false;
    }
    match kind {
        "containers" => {
            let state = &detail["State"];
            state["Status"] == "exited"
                && state["Running"] == false
                && ["Paused", "Restarting", "Dead"]
                    .iter()
                    .all(|k| state[*k] == false)
                && state["FinishedAt"] == row["finishedAt"]
                && detail["Name"].as_str().and_then(|n| n.strip_prefix('/')) == row["name"].as_str()
        }
        "images" => report::names(detail).is_some_and(|names| json!(names) == row["aliases"]),
        _ => false,
    }
}

fn preflight(s: &Snapshot, row: &Value, stop: &dyn Fn() -> bool) -> Result<UnixStream> {
    let mut fd = s.endpoint.connect()?;
    let mut read = |query| http::get(&mut fd, s.minor, query, stop);
    if engine_key(&read(Query::Info)?)? != s.key {
        return Err(super::CHANGED.into());
    }
    let key = row["key"].as_str().ok_or(super::CHANGED)?;
    let detail = match key.split_once(':') {
        Some(("containers", id)) => read(Query::Container(id))?,
        Some(("images", id)) => {
            if read(Query::Consumers(id))? != json!([]) {
                return Err(super::CHANGED.into());
            }
            read(Query::Image(id))?
        }
        _ => return Err(super::CHANGED.into()),
    };
    if !unchanged(row, &detail) || stop() {
        return Err(super::CHANGED.into());
    }
    s.endpoint.verify()?;
    Ok(fd)
}

fn acknowledged(row: &Value, reply: &Value) -> bool {
    let key = row["key"].as_str().unwrap_or_default();
    if key.starts_with("containers:") {
        return reply.is_null();
    }
    let Some(id) = key.strip_prefix("images:") else {
        return false;
    };
    let Some(entries) = reply.as_array() else {
        return false;
    };
    let mut deleted = 0;
    for entry in entries {
        if !entry.as_object().is_some_and(|o| o.len() == 1) {
            return false;
        }
        if let Some(value) = entry["Deleted"].as_str() {
            if value == id {
                deleted += 1;
            } else if !value.strip_prefix("sha256:").is_some_and(report::digest) {
                return false;
            }
        } else if !row["aliases"]
            .as_array()
            .is_some_and(|a| a.contains(&entry["Untagged"]))
        {
            return false;
        }
    }
    deleted == 1
}

fn receipt(
    row: &Value,
    before: &Value,
    reply: std::result::Result<Value, Failure>,
    after: Option<&Value>,
) -> Value {
    let mut expected = keys(&before["groups"]);
    let remaining = after.and_then(|r| keys(&r["groups"]));
    if let (Some(old), Some(new), Some(key)) = (&mut expected, remaining, row["key"].as_str()) {
        if matches!(reply, Err(Failure::Status(409))) && *old == new {
            return json!({"status":"skipped","bytes":null,"message":"Docker 拒绝删除。请核对引用、运行状态或多个标签，未强制删除。"});
        }
        if old.remove(key) && *old == new && reply.as_ref().is_ok_and(|v| acknowledged(row, v)) {
            return json!({"status":"removed","bytes":row["bytes"],"message":"Docker 已确认删除，复扫核实仅目标对象消失，卷仍保留。"});
        }
    }
    json!({"status":"unknown","bytes":null,"message":"回执或删除后的清单未能核实。请重新扫描，勿重复提交。"})
}

pub(super) fn execute(s: &Snapshot, before: &Value, row: &Value, stop: &dyn Fn() -> bool) -> Value {
    let Ok(mut fd) = preflight(s, row, stop) else {
        return skipped();
    };
    let sent = Cell::new(false);
    let reply = http::delete_one(&mut fd, s.minor, row["key"].as_str().unwrap(), stop, &sent);
    if !sent.get() {
        return skipped();
    }
    let after = scan_snapshot(stop).ok().filter(|(_, next)| {
        next.endpoint == s.endpoint && next.key == s.key && next.minor == s.minor
    });
    receipt(row, before, reply, after.as_ref().map(|(report, _)| report))
}

#[cfg(test)]
mod tests;
