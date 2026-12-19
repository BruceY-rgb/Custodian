use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::{hash_map::Entry, HashMap};

mod cache;
mod projects;
mod resources;
pub(super) use resources::{names, reconcile_aliases};
#[cfg(test)]
mod tests;

pub(super) fn summarize(
    api_minor: u32,
    started_ms: i64,
    df: &Value,
    containers: &Value,
    dangling: &Value,
    finishes: &HashMap<String, String>,
    buildkit: Option<&[super::buildkit::Record]>,
) -> Value {
    let read = |legacy: &str, usage: &str, key: fn(&Value) -> Option<String>| {
        Group::read(api_minor, df, legacy, usage, key)
    };
    let mut images = read("Images", "ImageUsage", image_key);
    let mut container_group = read("Containers", "ContainerUsage", container_key);
    let mut volumes = read("Volumes", "VolumeUsage", volume_key);
    let mut cache = read("BuildCache", "BuildCacheUsage", |item| {
        identifier(&item["ID"]).map(str::to_owned)
    });
    let (mut rows, references) =
        resources::containers(&mut container_group, containers, finishes, started_ms);
    let image_rows = resources::images(&mut images, &references, dangling);
    let volume_rows = resources::volumes(&mut volumes, &references);
    projects::verify_targets(&mut rows, &image_rows, &volume_rows);
    let cache_rows = cache::rows(&mut cache, started_ms, buildkit);
    json!([
        images.output("images", image_rows),
        container_group.output("containers", rows),
        volumes.output("volumes", volume_rows),
        cache.output("cache", cache_rows)
    ])
}

// The engine and built-in builder are fixed for one report. Keys are local to it.
#[derive(Default)]
struct Group<'a> {
    items: HashMap<String, &'a Value>,
    bytes: Option<u64>,
    reclaimable: Option<u64>,
    warnings: Vec<&'static str>,
}

impl<'a> Group<'a> {
    fn read(
        minor: u32,
        df: &'a Value,
        legacy: &str,
        verbose: &str,
        key: fn(&Value) -> Option<String>,
    ) -> Self {
        let mut group = Self::default();
        let usage = &df[verbose];
        let items = match minor {
            51 => df[legacy].as_array(),
            52 | 56 if usage.is_object() => {
                // Docker omits zero-valued usage fields and empty item lists.
                if usage.as_object().is_some_and(|object| object.is_empty()) {
                    group.bytes = Some(0);
                    group.reclaimable = Some(0);
                    return group;
                }
                group.bytes = number(&usage["TotalSize"]);
                group.reclaimable = number(&usage["Reclaimable"]);
                if ["TotalSize", "Reclaimable", "ActiveCount"]
                    .iter()
                    .any(|key| usage.get(key).is_some_and(|value| number(value).is_none()))
                    || group
                        .reclaimable
                        .zip(group.bytes)
                        .is_some_and(|(r, b)| r > b)
                {
                    group.warnings.push("空间统计未核实");
                    group.reclaimable = None;
                }
                usage["Items"].as_array()
            }
            _ => None,
        };
        let Some(items) = items else {
            group.warnings.push("未完整读取明细");
            return group;
        };
        let equal = if legacy == "BuildCache" {
            cache::same_record
        } else {
            Value::eq
        };
        if let Some(map) = index(items, key, equal) {
            group.items = map;
        } else {
            group.warnings.push("对象标识缺失或重复记录冲突");
            return group;
        }
        if minor != 51 {
            let count = group.items.len() as u64;
            let total = usage.get("TotalCount").map_or(Some(0), number);
            let conflicting_active = legacy == "BuildCache"
                && number(&usage["ActiveCount"]).is_some_and(|n| {
                    let active = group.items.values().filter(|v| v["InUse"] == true).count() as u64;
                    let idle = group.items.values().filter(|v| v["InUse"] == false).count() as u64;
                    n < active || n > count - idle
                });
            if total != Some(count)
                || conflicting_active
                || number(&usage["ActiveCount"]).is_some_and(|n| n > count)
                || (count == 0
                    && (group.bytes.unwrap_or_default() > 0
                        || group.reclaimable.unwrap_or_default() > 0))
            {
                group.warnings.push("未完整读取，分类统计与明细数量不符");
            }
        }
        group
    }

    fn output(self, kind: &str, rows: Vec<Value>) -> Value {
        json!({
            "kind":kind, "bytes":self.bytes, "reclaimable":self.reclaimable,
            "warning":(!self.warnings.is_empty()).then(|| self.warnings.join("；")),
            "rows":rows
        })
    }
}

fn index(
    items: &[Value],
    key: fn(&Value) -> Option<String>,
    equal: fn(&Value, &Value) -> bool,
) -> Option<HashMap<String, &Value>> {
    let mut map = HashMap::with_capacity(items.len());
    for item in items {
        match map.entry(key(item)?) {
            Entry::Vacant(slot) => {
                slot.insert(item);
            }
            Entry::Occupied(slot) if !equal(slot.get(), item) => return None,
            _ => {}
        }
    }
    Some(map)
}

fn identifier(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| valid_name(s))
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

pub(super) fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

pub(super) fn image_id(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|s| s.strip_prefix("sha256:").is_some_and(digest))
}

fn image_key(item: &Value) -> Option<String> {
    image_id(&item["Id"]).map(str::to_owned)
}

fn container_key(item: &Value) -> Option<String> {
    item["Id"].as_str().filter(|s| digest(s)).map(str::to_owned)
}

fn volume_key(item: &Value) -> Option<String> {
    Some(format!(
        "{}:{}",
        identifier(&item["Driver"])?,
        identifier(&item["Name"])?
    ))
}

fn number(value: &Value) -> Option<u64> {
    // The webview must be able to represent the integer without rounding.
    value.as_u64().filter(|&n| n < (1 << 53))
}

fn time(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .filter(|t| t.timestamp() > 0)
        .map(|t| t.to_utc())
}
