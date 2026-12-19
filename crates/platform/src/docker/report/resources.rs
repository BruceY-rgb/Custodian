use super::projects::{self, Consumers, Projects};
use super::{
    container_key, identifier, image_id, image_key, index, number, time, valid_name, volume_key,
    Group,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub(super) struct References {
    images: Option<Consumers>,
    volumes: Option<Consumers>,
    projects: Projects,
}

fn mounts(item: &Value) -> Option<HashSet<String>> {
    let mut volumes = HashSet::new();
    for mount in item["Mounts"].as_array()? {
        match mount["Type"].as_str()? {
            "volume" => {
                volumes.insert(volume_key(mount)?);
            }
            "bind" | "tmpfs" | "npipe" | "image" | "cluster" => {}
            _ => return None,
        }
    }
    Some(volumes)
}

fn project(item: &Value) -> Option<String> {
    let labels = &item["Labels"];
    let project = projects::label(item)?;
    Some(match identifier(&labels["com.docker.compose.service"]) {
        Some(service) => format!("{project} / {service}"),
        None => project.to_owned(),
    })
}

fn status(state: &str) -> &'static str {
    match state {
        "running" => "运行中",
        "paused" => "已暂停",
        "exited" => "已退出",
        "created" => "已创建",
        "restarting" => "重启中",
        "removing" => "移除中",
        "dead" => "已失效",
        _ => "状态未知",
    }
}

pub(super) fn containers(
    group: &mut Group<'_>,
    list: &Value,
    finishes: &HashMap<String, String>,
    started_ms: i64,
) -> (Vec<Value>, References) {
    let all = list
        .as_array()
        .and_then(|items| index(items, container_key, Value::eq));
    let consistent = group.warnings.is_empty()
        && all.as_ref().is_some_and(|all| {
            group.items.len() == all.len() && group.items.keys().all(|id| all.contains_key(id))
        });
    if !consistent {
        group.warnings.push("全状态容器清单未核实");
    }
    let mut refs = References {
        images: consistent.then(Consumers::new),
        volumes: consistent.then(Consumers::new),
        projects: Projects::default(),
    };
    let mut rows = Vec::new();
    for (id, item) in &group.items {
        let other = all
            .as_ref()
            .and_then(|all| all.get(id))
            .copied()
            .unwrap_or(&Value::Null);
        let key = format!("containers:{id}");
        let mut targets = Vec::new();
        match image_id(&item["ImageID"]) {
            Some(image) if item["ImageID"] == other["ImageID"] => {
                targets.push(format!("images:{image}"));
                if let Some(images) = &mut refs.images {
                    images
                        .entry(image.to_owned())
                        .or_default()
                        .insert(key.clone());
                }
            }
            _ => refs.images = None,
        }
        let image_verified = !targets.is_empty();
        let mount_count = match mounts(item) {
            Some(volumes)
                if mounts(other).as_ref() == Some(&volumes)
                    && item["Mounts"].as_array().map(Vec::len)
                        == other["Mounts"].as_array().map(Vec::len) =>
            {
                for volume in volumes {
                    targets.push(format!("volumes:{volume}"));
                    if let Some(counts) = &mut refs.volumes {
                        counts.entry(volume).or_default().insert(key.clone());
                    }
                }
                item["Mounts"].as_array().map(Vec::len)
            }
            _ => {
                refs.volumes = None;
                None
            }
        };
        let state = item["State"].as_str().unwrap_or_default();
        let stable = item["State"] == other["State"] && status(state) != "状态未知";
        let at = if stable && state == "exited" {
            finishes
                .get(id)
                .and_then(|s| time(s))
                .map(|t| t.timestamp_millis())
                .filter(|&t| t <= started_ms)
        } else {
            None
        };
        let stable = stable && (state != "exited" || at.is_some());
        let (decision, reason) = if !stable {
            ("unknown", "状态已变化或详情未核实")
        } else if state == "exited" {
            ("protected", "可写层可能包含未保存的数据")
        } else {
            ("protected", "非退出状态")
        };
        let name = item["Names"][0]
            .as_str()
            .map(|s| s.trim_start_matches('/'))
            .filter(|s| valid_name(s))
            .unwrap_or(&id[..12]);
        let project = project(item).filter(|p| project(other).as_ref() == Some(p));
        let linked = stable && consistent && mount_count.is_some() && image_verified;
        targets.sort_unstable();
        let dependencies = linked.then_some(targets);
        let mut row = json!({
            "containerState":stable.then_some(state), "refKeys":dependencies,
            "key":key, "name":name, "state":decision, "reason":reason,
            "detail":if stable {status(state)} else {"状态未核实"}, "at":at, "project":project,
            "bytes":number(&item["SizeRw"]), "refs":mount_count,
        });
        if at.is_some() {
            row["finishedAt"] = json!(finishes.get(id));
        }
        let label = projects::container_label(item, other).filter(|_| stable && consistent);
        refs.projects.container(&mut row, label);
        rows.push(row);
    }
    rows.sort_unstable_by(|a, b| {
        let order = |v: &Value| v["at"].as_i64().unwrap_or(i64::MAX);
        order(a)
            .cmp(&order(b))
            .then_with(|| a["key"].as_str().cmp(&b["key"].as_str()))
    });
    (rows, refs)
}

fn checked_count(counts: Option<&Consumers>, id: &str, reported: &Value) -> Option<u64> {
    let observed = counts?.get(id).map_or(0, |users| users.len() as u64);
    number(reported).filter(|&n| n == observed)
}

pub(super) fn volumes(group: &mut Group<'_>, refs: &References) -> Vec<Value> {
    let volumes = refs
        .volumes
        .as_ref()
        .filter(|_| group.warnings.is_empty())
        .filter(|counts| counts.keys().all(|key| group.items.contains_key(key)));
    if volumes.is_none() {
        group.warnings.push("容器挂载与卷清单未核实");
    }
    let mut rows = Vec::new();
    for (id, item) in &group.items {
        let usage = &item["UsageData"];
        let count = checked_count(volumes, id, &usage["RefCount"]);
        let (state, reason) = match count {
            None => ("unknown", "挂载或引用数未核实"),
            Some(0) => ("protected", "无容器引用，仍可能保存持久数据"),
            Some(_) => ("protected", "仍有容器挂载"),
        };
        let mut row = json!({
            "key":format!("volumes:{id}"), "name":item["Name"], "detail":item["Driver"],
            "state":state, "reason":reason, "refs":count, "unreferenced":count==Some(0),
            "bytes":number(&usage["Size"]),
        });
        refs.projects.resource(
            &mut row,
            item,
            None,
            refs.volumes.as_ref().and_then(|map| map.get(id)),
        );
        rows.push(row);
    }
    rows.sort_unstable_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    rows
}

pub(in crate::docker) fn names(item: &Value) -> Option<Vec<&str>> {
    let mut names = Vec::new();
    for key in ["RepoTags", "RepoDigests"] {
        for value in item[key].as_array()? {
            let name = value.as_str()?;
            if matches!(name, "<none>:<none>" | "<none>@<none>") {
                continue;
            }
            if name.is_empty()
                || name.len() > 512
                || !name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-/:@[]".contains(&c))
            {
                return None;
            }
            names.push(name);
        }
    }
    names.sort_unstable();
    names.dedup();
    Some(names)
}

fn is_tag(name: &str) -> bool {
    !name.contains('@')
        && name != "<none>:<none>"
        && !name.starts_with("sha256:")
        && name
            .rsplit_once(':')
            .is_some_and(|(repo, tag)| !repo.is_empty() && !tag.is_empty() && !tag.contains('/'))
}

// Engine may omit aliases for a second tag in /system/df. Only accept
// additional digests for exactly this ID and an already listed repository.
pub(in crate::docker) fn reconcile_aliases(row: &mut Value, detail: &Value) -> Option<()> {
    let id = row["key"].as_str()?.strip_prefix("images:")?;
    if detail["Id"] != id {
        return None;
    }
    let current = names(detail)?;
    let expected: HashSet<_> = row["aliases"]
        .as_array()?
        .iter()
        .map(Value::as_str)
        .collect::<Option<_>>()?;
    let seen: HashSet<_> = current.iter().copied().collect();
    let repos: HashSet<_> = expected
        .iter()
        .filter(|name| is_tag(name))
        .filter_map(|name| name.rsplit_once(':').map(|v| v.0))
        .collect();
    if !expected.is_subset(&seen)
        || seen.difference(&expected).any(|extra| {
            !extra
                .split_once('@')
                .is_some_and(|(repo, digest)| digest == id && repos.contains(repo))
        })
    {
        return None;
    }
    row["detail"] = json!(format!(
        "{} 个标签 · {} 个摘要",
        row["tagCount"],
        current.iter().filter(|name| name.contains('@')).count()
    ));
    row["aliases"] = json!(current);
    Some(())
}

pub(super) fn images(group: &mut Group<'_>, refs: &References, dangling: &Value) -> Vec<Value> {
    let complete = group.warnings.is_empty();
    let dangling = dangling
        .as_array()
        .and_then(|items| index(items, image_key, Value::eq))
        .filter(|set| set.keys().all(|id| group.items.contains_key(id)));
    if dangling.is_none() {
        group.warnings.push("悬空镜像清单未核实");
    }
    let unmatched = refs
        .images
        .as_ref()
        .is_none_or(|counts| counts.keys().any(|key| !group.items.contains_key(key)));
    if unmatched {
        group.warnings.push("全状态容器引用未核实");
    }
    let mut rows = Vec::new();
    for (id, item) in &group.items {
        let size = number(&item["Size"]);
        let unique = size
            .zip(number(&item["SharedSize"]))
            .and_then(|(n, s)| n.checked_sub(s));
        let mut count = checked_count(refs.images.as_ref(), id, &item["Containers"]);
        let descriptor = &item["Descriptor"];
        let multi = descriptor["mediaType"]
            .as_str()
            .is_some_and(|s| s.contains("image.index") || s.contains("manifest.list"));
        if (unmatched && count == Some(0))
            || item
                .get("Manifests")
                .is_some_and(|m| !m.as_array().is_some_and(Vec::is_empty))
            || descriptor.get("digest").is_some_and(|digest| digest != id)
        {
            count = None;
        }
        let names = names(item);
        let listed = dangling.as_ref().and_then(|set| set.get(id));
        if !complete
            || listed.is_some_and(|row| {
                row.get("Containers")
                    .is_some_and(|n| n != -1 && n.as_u64() != count)
                    || ["Descriptor", "Manifests"]
                        .iter()
                        .any(|k| row.get(k).is_some() && row[*k] != item[*k])
            })
        {
            count = None;
        }
        let (state, reason) = match count {
            None => ("unknown", "镜像引用数或平台关系未核实"),
            Some(n) if n > 0 => ("protected", "仍有容器引用"),
            _ if names.is_none() => ("unknown", "名称或摘要未核实"),
            _ if names.as_ref().is_some_and(|n| !n.is_empty()) => {
                ("protected", "无容器引用，仍有名称或摘要")
            }
            _ if !complete || dangling.is_none() => ("unknown", "悬空状态未核实"),
            _ if listed.is_none() => ("protected", "引擎未判定为悬空"),
            _ if multi => ("unknown", "多平台镜像关系未核实"),
            _ if listed.is_some_and(|row| {
                ["RepoTags", "RepoDigests"]
                    .iter()
                    .any(|k| row.get(k).is_some() && row[*k] != item[*k])
            }) =>
            {
                ("unknown", "镜像名称或摘要已变化")
            }
            _ => ("review", "引擎已确认悬空"),
        };
        let tags = item["RepoTags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|t| is_tag(t))
            .collect::<HashSet<_>>();
        let tagged = count == Some(0)
            && names.is_some()
            && !tags.is_empty()
            && listed.is_none()
            && dangling.is_some()
            && !unmatched
            && complete;
        let names = names.unwrap_or_default();
        let name = names
            .iter()
            .copied()
            .find(|n| is_tag(n))
            .or_else(|| names.first().copied())
            .unwrap_or(&id[7..19]);
        let mut detail = Vec::new();
        if names.len() > 1 {
            detail.push(format!("另有 {} 个名称", names.len() - 1));
        }
        if names
            .iter()
            .any(|s| s.contains('@') || s.starts_with("sha256:"))
        {
            detail.push("含摘要引用".to_owned());
        }
        let mut row = json!({
            "key":format!("images:{id}"), "name":name, "detail":detail.join(" · "),
            "state":state, "reason":reason, "refs":count, "unreferenced":count==Some(0),
            "dangling":state=="review", "bytes":size, "uniqueBytes":unique,
        });
        row["aliases"] = json!(names);
        row["tagged"] = json!(tagged);
        row["tagCount"] = json!(tags.len());
        row["multiPlatform"] = json!(multi);
        refs.projects.resource(
            &mut row,
            item,
            listed.copied(),
            refs.images.as_ref().and_then(|map| map.get(id)),
        );
        rows.push(row);
    }
    rows.sort_unstable_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    rows
}
