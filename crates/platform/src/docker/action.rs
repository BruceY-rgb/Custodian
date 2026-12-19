use super::{
    buildkit::{self, Inventory, Record},
    scan_snapshot,
    trust::Endpoint,
    Result,
};
use serde_json::{json, Value};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
};
mod objects;
#[derive(PartialEq)]
enum Target {
    Cache(Record),
    Object(Value),
}

pub struct Snapshot {
    endpoint: Endpoint,
    minor: u32,
    key: String,
    eligible: HashSet<String>,
    graph: Vec<Record>,
    objects: HashMap<String, Value>,
}
pub struct Candidate {
    pub key: String,
    pub bytes: u64,
    endpoint: Endpoint,
    minor: u32,
    engine: String,
    target: Target,
}
const CHANGED: &str = "Docker 对象或引用已变化，请重新扫描。";
impl Snapshot {
    pub(super) fn new(
        endpoint: Endpoint,
        minor: u32,
        key: String,
        groups: &mut Value,
        inventory: Option<Inventory>,
    ) -> Self {
        let mut eligible = HashSet::new();
        let supported = inventory.as_ref().is_some_and(|i| i.supported);
        for group in groups
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|g| g["kind"] == "cache")
        {
            if inventory.is_some() && !supported && group["warning"].is_null() {
                group["warning"] = "当前 BuildKit 版本仅支持扫描。".into();
            }
            let verified = supported && group["warning"].is_null();
            for row in group["rows"].as_array_mut().unwrap() {
                if !verified {
                    row["eligible"] = false.into()
                }
                if row["eligible"] == true {
                    if let Some(id) = row["key"].as_str().and_then(|s| s.strip_prefix("cache:")) {
                        eligible.insert(id.to_owned());
                    }
                }
            }
        }
        Self {
            endpoint,
            minor,
            key,
            eligible,
            objects: objects::candidates(groups),
            graph: inventory.map(|i| i.rows).unwrap_or_default(),
        }
    }
    pub fn engine_key(&self) -> &str {
        &self.key
    }
    pub fn preview(&self, key: &str) -> Result<Candidate> {
        if let Some(row) = self.objects.get(key) {
            return Ok(Candidate {
                key: key.to_owned(),
                bytes: row["bytes"].as_u64().ok_or(CHANGED)?,
                endpoint: self.endpoint.clone(),
                minor: self.minor,
                engine: self.key.clone(),
                target: Target::Object(row.clone()),
            });
        }
        let id = key
            .strip_prefix("cache:")
            .filter(|id| self.eligible.contains(*id))
            .ok_or(CHANGED)?;
        let record = self
            .graph
            .iter()
            .find(|r| r.id == id)
            .ok_or(CHANGED)?
            .clone();
        Ok(Candidate {
            key: key.into(),
            bytes: record.size as u64,
            endpoint: self.endpoint.clone(),
            minor: self.minor,
            engine: self.key.clone(),
            target: Target::Cache(record),
        })
    }
}

fn skipped() -> Value {
    json!({"status":"skipped","bytes":null,"message":"未发送清理请求。授权、对象状态或引用关系未通过复查。"})
}

// No retry after dispatch. Neither a missing ID nor a successful stream on
// its own proves that this operation removed the selected object.
fn receipt(
    target: &Record,
    before: &[Record],
    reply: Result<Option<String>>,
    after: Option<&[Record]>,
) -> Value {
    if let Some(rows) = after {
        if matches!(&reply,Ok(Some(id)) if *id==target.id)
            && rows
                .iter()
                .map(|r| &r.id)
                .eq(before.iter().filter(|r| r.id != target.id).map(|r| &r.id))
            && !rows.iter().any(|r| r.parents.contains(&target.id))
        {
            return json!({"status":"removed","bytes":target.size,"message":"BuildKit 已确认处理该记录，复查时未发现其他缓存记录消失。"});
        }
        if matches!(reply, Ok(None)) && rows == before {
            return json!({"status":"skipped","bytes":null,"message":"BuildKit 未处理这条缓存，记录仍在。"});
        }
    }
    json!({"status":"unknown","bytes":null,"message":"无法同时核实 BuildKit 回执和清理后清单，请勿重复提交。"})
}

pub fn execute(candidate: Candidate, cancelled: &dyn Fn() -> bool) -> Result<Value> {
    let Ok((before, fresh)) = scan_snapshot(cancelled) else {
        return Ok(skipped());
    };
    if fresh.endpoint != candidate.endpoint
        || fresh.key != candidate.engine
        || fresh.minor != candidate.minor
        || !matches!(fresh.preview(&candidate.key),Ok(c) if c.target==candidate.target && c.bytes==candidate.bytes)
    {
        return Ok(skipped());
    }
    let record = match &candidate.target {
        Target::Object(row) => return Ok(objects::execute(&fresh, &before, row, cancelled)),
        Target::Cache(record) => record,
    };
    let dispatched = Cell::new(false);
    let target = buildkit::Target {
        record,
        graph: &fresh.graph,
        dispatched: &dispatched,
    };
    let reply = target.submit(&fresh.endpoint, fresh.minor, &fresh.key, cancelled);
    if !dispatched.get() {
        return Ok(skipped());
    }
    let after = buildkit::read(&fresh.endpoint, fresh.minor, &fresh.key, cancelled)
        .ok()
        .filter(|i| i.supported && fresh.endpoint.verify().is_ok());
    Ok(receipt(
        target.record,
        target.graph,
        reply,
        after.as_ref().map(|i| i.rows.as_slice()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absence_is_not_a_receipt_and_the_rest_of_the_graph_must_survive() {
        let target = Record {
            id: "a".repeat(25),
            size: 8192,
            ..Default::default()
        };
        let other = Record {
            id: "b".repeat(25),
            ..Default::default()
        };
        let before = [target.clone(), other.clone()];
        let after = [other.clone()];
        let confirmed = Ok(Some(target.id.clone()));
        let report = |reply, rows| receipt(&target, &before, reply, rows);
        let ok = report(confirmed.clone(), Some(&after));
        assert_eq!(ok["status"], "removed");
        assert_eq!(ok["bytes"], 8192);
        assert_eq!(report(Ok(None), Some(&before))["status"], "skipped");
        for value in [
            report(Ok(None), Some(&after)),
            report(Err("timeout".into()), Some(&after)),
            report(Ok(Some(other.id)), Some(&after)),
            report(confirmed.clone(), None),
            report(confirmed.clone(), Some(&before)),
            report(confirmed, Some(&[])),
        ] {
            assert_eq!(value["status"], "unknown");
            assert_eq!(value["bytes"], Value::Null);
        }
    }
}
