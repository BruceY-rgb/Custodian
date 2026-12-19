use super::super::super::buildkit::Record;
use super::{cache, json, summarize, HashMap, Value, NOW};

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbb";
const C: &str = "ccccccccccccccccccccccccc";

pub(super) fn matching(items: &Value) -> Vec<Record> {
    let mut result = HashMap::new();
    for item in items.as_array().into_iter().flatten() {
        let ns = |key: &str| {
            chrono::DateTime::parse_from_rfc3339(item[key].as_str()?)
                .ok()?
                .timestamp_nanos_opt()
        };
        let id = item["ID"].as_str().unwrap();
        let parents = item
            .get("Parents")
            .unwrap_or(&item[" Parents"])
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s.as_str().unwrap().to_owned())
            .collect();
        result.entry(id).or_insert_with(|| Record {
            id: id.to_owned(),
            parents,
            kind: item["Type"].as_str().unwrap().to_owned(),
            size: item["Size"].as_i64().unwrap(),
            in_use: item["InUse"] == true,
            shared: item["Shared"] == true,
            mutable: item["Mutable"] == true,
            uses: 1,
            created_ns: ns("CreatedAt").unwrap(),
            last_ns: ns("LastUsedAt"),
        });
    }
    result.into_values().collect()
}

fn group(items: &Value, records: Option<&[Record]>) -> Value {
    summarize(
        51,
        NOW,
        &json!({"BuildCache":items}),
        &json!([]),
        &json!([]),
        &HashMap::new(),
        records,
    )[3]
    .take()
}

fn row<'a>(result: &'a Value, id: &str) -> &'a Value {
    result["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == format!("cache:{id}"))
        .unwrap()
}

#[test]
fn only_verified_immutable_leaves_with_positive_sizes_and_full_ids_are_eligible() {
    for kind in ["regular", "source.local", "source.git.checkout"] {
        let mut leaf = cache(B, 2);
        leaf["Type"] = json!(kind);
        leaf[" Parents"] = json!([A]);
        leaf["LastUsedAt"] = json!("2024-12-24T23:59:59.999999999Z");
        let items = json!([cache(A, 1), leaf]);
        let result = group(&items, Some(&matching(&items)));
        assert_eq!(row(&result, A)["eligible"], false);
        assert_eq!(row(&result, B)["mutable"], false);
        assert_eq!(row(&result, B)["eligible"], true);
    }
    let mut items = vec![
        cache(A, 0),
        cache("short", 1),
        cache(&"X".repeat(25), 1),
        cache(&"a".repeat(26), 1),
    ];
    for (index, (key, value)) in [
        ("Type", json!("internal")),
        ("Type", json!("frontend")),
        ("Type", json!("other")),
        ("Type", json!("exec.cachemount")),
        ("InUse", json!(true)),
        ("Shared", json!(true)),
        ("Mutable", json!(true)),
        ("LastUsedAt", json!("2024-12-25T00:00:00Z")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut item = cache(&format!("{index:025}"), 1);
        item[key] = value;
        items.push(item);
    }
    let items = Value::Array(items);
    let result = group(&items, Some(&matching(&items)));
    assert!(result["warning"].is_null());
    assert!(result["rows"]
        .as_array()
        .unwrap()
        .iter()
        .all(|r| r["eligible"] == false));
}

#[test]
fn mutable_merge_protects_both_parents_but_leaves_the_sibling_eligible() {
    let sibling = "ddddddddddddddddddddddddd";
    let mut merge = cache(C, 3);
    merge["Parents"] = json!([B, A]);
    let mut leaf = cache(sibling, 4);
    leaf[" Parents"] = json!([A]);
    let items = json!([cache(A, 1), cache(B, 2), merge, leaf]);
    let mut records = matching(&items);
    let changed = records.iter_mut().find(|r| r.id == C).unwrap();
    changed.mutable = true;
    changed.parents.reverse();
    let result = group(&items, Some(&records));
    for id in [A, B, C] {
        assert_eq!(row(&result, id)["state"], "protected");
        assert_eq!(row(&result, id)["eligible"], false);
    }
    assert_eq!(row(&result, sibling)["eligible"], true);
}

#[test]
fn missing_duplicate_or_conflicting_buildkit_fails_closed() {
    let mut child = cache(B, 2);
    child["Parents"] = json!([A]);
    let items = json!([cache(A, 1), child, cache(C, 3)]);
    let records = matching(&items);
    let mut partial = records.clone();
    partial.retain(|r| r.id != B);
    let mut duplicate = records.clone();
    duplicate.push(records[0].clone());
    for evidence in [None, Some(partial.as_slice()), Some(duplicate.as_slice())] {
        let result = group(&items, evidence);
        assert!(result["warning"].is_string());
        assert!(row(&result, B)["mutable"].is_null());
        assert!(result["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["eligible"] == false));
    }
    for (key, value) in [
        ("Mutable", Value::Null),
        ("Mutable", json!(true)),
        ("UsageCount", json!(0)),
        ("InUse", Value::Null),
        ("Shared", json!(true)),
        ("Size", json!(0)),
        ("Type", json!("source.local")),
        ("Parents", json!([])),
        ("CreatedAt", json!("2024-01-01T00:00:00.000000001Z")),
        ("LastUsedAt", json!("2024-12-01T00:00:00.000000001Z")),
    ] {
        let mut changed = items.clone();
        changed[1][key] = value;
        let result = group(&changed, Some(&records));
        assert!(row(&result, B)["mutable"].is_null(), "{key}");
        assert!(
            result["rows"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["eligible"] == false),
            "{key}"
        );
    }
    for key in [
        "UsageCount",
        "CreatedAt",
        "LastUsedAt",
        "Shared",
        "InUse",
        "Type",
        "Size",
    ] {
        let mut changed = items.clone();
        changed[1].as_object_mut().unwrap().remove(key);
        let result = group(&changed, Some(&records));
        assert_eq!(row(&result, A)["state"], "protected", "{key}");
        assert!(row(&result, B)["mutable"].is_null(), "{key}");
        assert_eq!(row(&result, C)["eligible"], false, "{key}");
    }
}

#[test]
fn disputed_graph_or_stale_full_id_cannot_leave_a_hidden_parent_reviewable() {
    let mut child = cache(B, 2);
    child["Parents"] = json!([A]);
    let original = json!([cache(A, 1), child]);
    let records = matching(&original);
    let mut wrong_parent = original.clone();
    wrong_parent[1]["Parents"] = json!([]);
    let mut stale = original.clone();
    stale[1]["ID"] = json!("bbbbbbbbbbbbbbbbbbbbbbbbc");
    for items in [json!([cache(A, 1)]), wrong_parent, stale] {
        let result = group(&items, Some(&records));
        assert!(result["warning"].is_string());
        assert!(result["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["state"] == "unknown" && r["eligible"] == false));
    }
}

#[test]
fn eight_day_replay_protects_five_mutable_records_and_all_four_ancestors() {
    // Anonymized isolated Docker build. Preserve all byte counts and branch edges.
    let id = |i: usize| format!("{i:025}");
    let mut items = Vec::new();
    for (i, (size, parent)) in [
        (4096, None),
        (987136, None),
        (8192, None),
        (73728, None),
        (139264, Some(3)),
        (204800, Some(4)),
        (270336, Some(4)),
        (335872, Some(8)),
        (270336, Some(5)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut item = cache(&id(i), size);
        if i < 3 {
            item["Type"] = json!("source.local");
        }
        if let Some(index) = parent {
            item[" Parents"] = json!([id(index)]);
        }
        item["LastUsedAt"] = json!("2024-12-24T00:00:00Z");
        items.push(item);
    }
    let items = Value::Array(items);
    let mut records = matching(&items);
    for r in &mut records {
        r.mutable = matches!(r.id.parse::<usize>().unwrap(), 0..=2 | 6 | 7);
    }
    let result = group(&items, Some(&records));
    assert!(result["warning"].is_null());
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    assert_eq!(rows.iter().filter(|r| r["mutable"] == true).count(), 5);
    assert_eq!(
        rows.iter()
            .filter(|r| r["mutable"] == false && r["reason"].as_str().unwrap().contains("仍依赖"))
            .count(),
        4
    );
    assert!(rows
        .iter()
        .all(|r| r["state"] == "protected" && r["eligible"] == false));
}

#[test]
fn repeated_edges_are_sets_and_colliding_display_ids_remain_distinct() {
    let mut child = cache(B, 2);
    child["Parents"] = json!([A, A]);
    child["Mutable"] = json!(true);
    let other = "aaaaaaaaaaaabbbbbbbbbbbbb";
    let items = json!([cache(A, 1), child, cache(other, 3)]);
    let result = group(&items, Some(&matching(&items)));
    assert_eq!(row(&result, A)["state"], "protected");
    assert_eq!(row(&result, B)["parents"], json!([format!("cache:{A}")]));
    assert_eq!(row(&result, other)["eligible"], true);
    assert_ne!(row(&result, other)["name"], row(&result, A)["name"]);
}

#[test]
fn conflicting_cache_size_disables_execution_without_hiding_records() {
    let items = json!([cache(A, 42)]);
    for (bytes, eligible) in [(42, true), (71, false)] {
        let df = json!({"BuildCacheUsage":{"Items":items,"TotalCount":1,"TotalSize":bytes}});
        let result = summarize(
            56,
            NOW,
            &df,
            &json!([]),
            &json!([]),
            &HashMap::new(),
            Some(&matching(&items)),
        );
        let group = &result[3];
        assert_eq!(group["warning"].is_null(), eligible);
        assert_eq!(row(group, A)["eligible"], eligible);
        assert_eq!(row(group, A)["state"], "review");
    }
}
