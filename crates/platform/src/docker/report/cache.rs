use super::super::buildkit::Record as Evidence;
use super::{identifier, number, time, Group};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{json, Value};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

#[derive(PartialEq, Eq)]
enum State {
    Protected,
    Unknown,
    Review,
}

struct Record<'a> {
    id: &'a str,
    parents: Vec<&'a str>,
    kind: &'a str,
    size: Option<u64>,
    mutable: Option<bool>,
    leaf: bool,
    last: Option<DateTime<Utc>>,
    state: State,
    reasons: Vec<&'static str>,
}

impl Record<'_> {
    fn eligible(&self) -> bool {
        self.state == State::Review
            && self.leaf
            && self.mutable == Some(false)
            && self.size.is_some_and(|size| size > 0)
            && matches!(
                self.kind,
                "source.local" | "source.git.checkout" | "regular"
            )
            && self.id.len() == 25
            && self
                .id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    }
}

fn parents(item: &Value) -> Option<Vec<&str>> {
    fn read(value: &Value) -> Option<HashSet<&str>> {
        value
            .as_array()?
            .iter()
            .map(identifier)
            .collect::<Option<HashSet<_>>>()
    }
    let set = match (item.get("Parents"), item.get(" Parents")) {
        (Some(a), Some(b)) => {
            let set = read(a)?;
            if set != read(b)? {
                return None;
            }
            set
        }
        (Some(a), None) | (None, Some(a)) => read(a)?,
        // Both 1.51 and the verbose contracts use omitempty for root records.
        (None, None) => HashSet::new(),
    };
    if let Some(legacy) = item.get("Parent") {
        let parent = identifier(legacy)?;
        if !set.contains(parent) {
            return None;
        }
    }
    let mut ids: Vec<_> = set.into_iter().collect();
    ids.sort_unstable();
    Some(ids)
}

pub(super) fn same_record(a: &Value, b: &Value) -> bool {
    [
        "Type",
        "InUse",
        "Shared",
        "Mutable",
        "Size",
        "CreatedAt",
        "LastUsedAt",
        "UsageCount",
    ]
    .iter()
    .all(|key| a.get(key) == b.get(key))
        && parents(a) == parents(b)
}

// Mutable is omitted by Engine. Never join on display IDs, rounded bytes or
// millisecond timestamps: the two snapshots can straddle a build.
fn verified_mutable(
    item: &Value,
    created: DateTime<Utc>,
    last: DateTime<Utc>,
    evidence: &Evidence,
) -> Option<bool> {
    if let Some(flag) = item.get("Mutable") {
        if flag.as_bool()? != evidence.mutable {
            return None;
        }
    }
    (item["Type"].as_str()? == evidence.kind
        && number(&item["Size"])? as i64 == evidence.size
        && item["Shared"].as_bool()? == evidence.shared
        && item["InUse"].as_bool()? == evidence.in_use
        && number(&item["UsageCount"])? as i64 == evidence.uses
        && created.timestamp_nanos_opt()? == evidence.created_ns
        && Some(last.timestamp_nanos_opt()?) == evidence.last_ns)
        .then_some(evidence.mutable)
}

fn classify<'a>(
    id: &'a str,
    item: &'a Value,
    started_ms: i64,
    evidence: Option<&Evidence>,
) -> Record<'a> {
    let kind = identifier(&item["Type"]).unwrap_or("unknown");
    let size = number(&item["Size"]);
    let created = item["CreatedAt"].as_str().and_then(time);
    let last = item["LastUsedAt"].as_str().and_then(time);
    let mutable = evidence.and_then(|e| verified_mutable(item, created?, last?, e));
    let now = DateTime::from_timestamp_millis(started_ms);
    let mut reasons = Vec::new();
    if item["InUse"] == true {
        reasons.push("正在使用");
    }
    if item["Shared"] == true {
        reasons.push("共享缓存");
    }
    if mutable == Some(true) || item["Mutable"] == true {
        reasons.push("可变记录");
    }
    match kind {
        "exec.cachemount" => reasons.push("跨构建复用的缓存挂载"),
        "internal" | "frontend" => reasons.push("构建器内部记录"),
        _ => {}
    }
    let protected = !reasons.is_empty();
    if mutable.is_none() {
        reasons.push("BuildKit 可变状态未核实");
    }
    if !matches!(
        kind,
        "source.local"
            | "source.git.checkout"
            | "regular"
            | "exec.cachemount"
            | "internal"
            | "frontend"
    ) {
        reasons.push("缓存类型未知");
    }
    if !item["InUse"].is_boolean() || !item["Shared"].is_boolean() {
        reasons.push("使用或共享状态未知");
    }
    if size.is_none() {
        reasons.push("大小未知");
    }
    let age = match (created, last, now) {
        (Some(c), Some(l), Some(t)) if c <= l && l <= t => Some(t - l),
        _ => {
            reasons.push("创建或末次使用时间未核实");
            None
        }
    };
    let unknown = !reasons.is_empty();
    let recent = age.is_some_and(|d| d <= TimeDelta::hours(168));
    if recent {
        reasons.push("七天内使用过");
    }
    let state = if protected {
        State::Protected
    } else if unknown {
        State::Unknown
    } else if recent {
        State::Protected
    } else {
        State::Review
    };
    Record {
        id,
        parents: Vec::new(),
        kind,
        size,
        mutable,
        leaf: false,
        last,
        state,
        reasons,
    }
}

// Visit children first. A parent is ready once all child states are final.
// Any nodes left over belong to a cycle or depend on its outcome.
fn propagate(records: &mut [Record<'_>]) -> Option<()> {
    let by_id: HashMap<_, _> = records.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
    let mut children = vec![0usize; records.len()];
    for record in records.iter() {
        for id in &record.parents {
            children[*by_id.get(id)?] += 1;
        }
    }
    let mut ready: Vec<_> = (0..records.len()).filter(|&i| children[i] == 0).collect();
    for &index in &ready {
        records[index].leaf = true;
    }
    let mut visited = 0;
    while let Some(child) = ready.pop() {
        visited += 1;
        for edge in 0..records[child].parents.len() {
            let parent = by_id[records[child].parents[edge]];
            if records[child].state != State::Review && records[parent].state == State::Review {
                records[parent].state = State::Protected;
                records[parent].reasons.push("保留项或待核实项仍依赖");
            }
            children[parent] -= 1;
            if children[parent] == 0 {
                ready.push(parent);
            }
        }
    }
    (visited == records.len()).then_some(())
}

pub(super) fn rows(
    group: &mut Group<'_>,
    started_ms: i64,
    buildkit: Option<&[Evidence]>,
) -> Vec<Value> {
    let mut records = Vec::with_capacity(group.items.len());
    let mut valid = group.warnings.is_empty();
    let evidence = buildkit.unwrap_or_default();
    let by_id: HashMap<_, _> = evidence.iter().map(|r| (r.id.as_str(), r)).collect();
    let unique = by_id.len() == evidence.len();
    valid &= by_id.keys().all(|id| group.items.contains_key(*id));
    let mut complete = unique && by_id.len() == group.items.len();
    for (id, item) in &group.items {
        let edges = parents(item);
        valid &= edges.is_some();
        // A disputed edge could conceal a dependent on either side. Stop
        // review for the whole graph, not just the node that changed.
        let matched = by_id.get(id.as_str()).copied().filter(|e| {
            let mut other: Vec<_> = e.parents.iter().map(String::as_str).collect();
            other.sort_unstable();
            other.dedup();
            let same = edges.as_ref() == Some(&other);
            valid &= same;
            unique && same
        });
        let mut record = classify(id, item, started_ms, matched);
        complete &= record.mutable.is_some();
        record.parents = edges.unwrap_or_default();
        records.push(record);
    }
    if !complete {
        group
            .warnings
            .push("BuildKit 与 Docker 缓存明细未完整核实，已停用缓存清理");
    }
    let measured = records.iter().try_fold(0u64, |n, r| n.checked_add(r.size?));
    if group.bytes.is_some() && group.bytes != measured {
        group
            .warnings
            .push("缓存占用与记录合计不符，已停用缓存清理");
        complete = false;
    }
    if !valid || propagate(&mut records).is_none() {
        group.warnings.push("缓存依赖关系未核实，暂停复核");
        for record in &mut records {
            record.state = State::Unknown;
            record.reasons.push("依赖关系未核实");
            record.parents.clear();
        }
    }
    records.sort_unstable_by_key(|r| {
        (
            !matches!(r.kind, "source.local" | "source.git.checkout"),
            r.last.is_none(),
            r.last,
            Reverse(r.size),
            r.id,
        )
    });
    let mut prefixes = HashMap::new();
    fn short(id: &str) -> &str {
        &id[..12.min(id.len())]
    }
    for r in &records {
        *prefixes.entry(short(r.id)).or_insert(0usize) += 1;
    }
    records.into_iter().map(|r| {
        let name = if prefixes[short(r.id)] > 1 { r.id } else { short(r.id) };
        let eligible = complete && r.eligible();
        let state = match r.state {
            State::Review => "review",
            State::Protected => "protected",
            State::Unknown => "unknown",
        };
        let parents: Vec<_> = r.parents.iter().map(|id| format!("cache:{id}")).collect();
        json!({
            "key": format!("cache:{}", r.id), "name": name,
            "subtype":r.kind,"bytes":r.size,"at":r.last.map(|l| l.timestamp_millis()),
            "state":state,"parents":parents,"mutable":r.mutable,"eligible":eligible,
            "reason":if r.reasons.is_empty() { "超过七天未使用".to_owned() } else {r.reasons.join("，")}
        })
    }).collect()
}
