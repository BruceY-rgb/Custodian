use super::identifier;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

const PROJECT: &str = "com.docker.compose.project";

pub(super) fn label(item: &Value) -> Option<&str> {
    identifier(&item["Labels"][PROJECT]).filter(|name| {
        !name.starts_with(['-', '_'])
            && name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'))
    })
}

pub(super) fn container_label<'a>(item: &'a Value, other: &Value) -> Option<&'a str> {
    label(item).filter(|&name| label(other) == Some(name))
}

pub(super) type Consumers = HashMap<String, BTreeSet<String>>;

#[derive(Default)]
pub(super) struct Projects {
    // A stable container can have no verified Compose label.
    labels: HashMap<String, Option<String>>,
}

impl Projects {
    pub(super) fn container(&mut self, row: &mut Value, project: Option<&str>) {
        if row["containerState"].is_string() {
            self.labels.insert(
                row["key"].as_str().unwrap().to_owned(),
                project.map(str::to_owned),
            );
        }
        row["projectNames"] = json!(project.as_slice());
        row["projectEvidence"] = if project.is_some() {
            "label"
        } else {
            "unknown"
        }
        .into();
    }

    pub(super) fn resource(
        &self,
        row: &mut Value,
        item: &Value,
        listed: Option<&Value>,
        users: Option<&BTreeSet<String>>,
    ) {
        row["projectNames"] = json!([]);
        row["projectEvidence"] = "unknown".into();
        row["refKeys"] = Value::Null;
        let empty = BTreeSet::new();
        let users = users.unwrap_or(&empty);
        if row["refs"].as_u64() != Some(users.len() as u64)
            || !users.iter().all(|key| self.labels.contains_key(key))
        {
            return;
        }
        row["refKeys"] = json!(users);
        let Some(mut names) = users
            .iter()
            .map(|key| self.labels[key].as_deref())
            .collect::<Option<BTreeSet<_>>>()
        else {
            return;
        };
        let labels = &item["Labels"];
        let direct = label(item);
        if listed
            .and_then(|other| other.get("Labels"))
            .is_some_and(|other| other.get(PROJECT) != labels.get(PROJECT))
            || (!labels.is_null() && !labels.is_object())
            || (labels.get(PROJECT).is_some() && direct.is_none())
        {
            return;
        }
        if let Some(name) = direct {
            if !names.is_empty() && !names.contains(name) {
                return;
            }
            names.insert(name);
        }
        row["projectEvidence"] = match names.len() {
            0 => "unknown",
            1 if direct.is_some() => "label",
            1 => "reference",
            _ => "shared",
        }
        .into();
        row["projectNames"] = json!(names);
    }
}

// Publish a container's dependencies only if all corresponding reverse
// references were verified against Engine counts and the full inventory.
pub(super) fn verify_targets(containers: &mut [Value], images: &[Value], volumes: &[Value]) {
    let verified: HashSet<_> = images
        .iter()
        .chain(volumes)
        .filter(|row| row["refKeys"].is_array())
        .filter_map(|row| row["key"].as_str())
        .collect();
    for row in containers {
        if row["refKeys"].as_array().is_some_and(|keys| {
            keys.iter()
                .any(|key| !key.as_str().is_some_and(|k| verified.contains(k)))
        }) {
            row["refKeys"] = Value::Null;
        }
    }
}
