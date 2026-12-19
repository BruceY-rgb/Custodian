use super::summarize;
use serde_json::{json, Value};
use std::collections::HashMap;

mod eligibility;
mod projects;

const NOW: i64 = 1_735_689_600_000; // 2025-01-01T00:00:00Z

fn report(minor: u32, df: Value) -> Value {
    let items = if minor == 51 {
        &df["BuildCache"]
    } else {
        &df["BuildCacheUsage"]["Items"]
    };
    let evidence = eligibility::matching(items);
    summarize(
        minor,
        NOW,
        &df,
        &json!([]),
        &json!([]),
        &HashMap::new(),
        Some(&evidence),
    )
}

fn cache(id: &str, size: u64) -> Value {
    json!({
        "ID":id, "Type":"regular", "Size":size, "InUse":false, "Shared":false,
        "CreatedAt":"2024-01-01T00:00:00Z","LastUsedAt":"2024-12-01T00:00:00Z",
        "UsageCount":1,"Description":"private-command"
    })
}

fn cache_group(items: Value) -> Value {
    report(51, json!({"BuildCache":items}))[3].take()
}

fn review(group: &Value) -> Vec<(&str, u64)> {
    group["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["state"] == "review")
        .map(|r| (r["key"].as_str().unwrap(), r["bytes"].as_u64().unwrap()))
        .collect()
}

#[test]
fn versions_use_one_ledger_and_require_explicit_evidence_of_zero() {
    let legacy = json!({"Images":[],"Containers":[],"Volumes":[],"BuildCache":[cache("A",42)],
        "ImageUsage":{}, "ContainerUsage":{}, "VolumeUsage":{}, "BuildCacheUsage":{}});
    let old = report(51, legacy.clone());
    assert_eq!(review(&old[3]), [("cache:A", 42)]);
    assert!(old[3]["bytes"].is_null());
    assert!(old[3]["reclaimable"].is_null());
    for minor in [52, 56] {
        let result = report(minor, legacy.clone());
        for group in result.as_array().unwrap() {
            assert_eq!(group["bytes"], 0);
            assert_eq!(group["reclaimable"], 0);
            assert!(group["warning"].is_null());
            assert_eq!(group["rows"], json!([]));
        }
        for usage in [
            Value::Null,
            json!({"TotalCount":1}),
            json!({"TotalSize":1}),
            json!({"TotalCount":2, "Items":[cache("A",42),cache("A",42)]}),
            json!({"TotalCount":1, "Items":[], "TotalSize":42}),
            json!({"Items":null}),
        ] {
            let group = &report(minor, json!({"BuildCacheUsage":usage}))[3];
            assert!(group["warning"].is_string());
            assert!(review(group).is_empty());
        }
        let result = report(
            minor,
            json!({"BuildCacheUsage":{"Items":[cache("A",42),cache("A",42)],"TotalCount":1,"TotalSize":71,"Reclaimable":13}}),
        );
        assert_eq!(review(&result[3]), [("cache:A", 42)]);
        assert_eq!(result[3]["bytes"], 71);
        assert_eq!(result[3]["reclaimable"], 13);
    }
    for minor in [51, 52, 56, 55] {
        for group in report(minor, json!({})).as_array().unwrap() {
            assert!(group["bytes"].is_null() && group["warning"].is_string());
        }
    }
}

#[test]
fn cache_fixture_checks_age_order_dependency_and_repeat_scan() {
    let mut items: Vec<_> = ["A", "B", "C", "D", "E", "F", "G", "H", "I"]
        .iter()
        .enumerate()
        .map(|(i, id)| cache(id, 100 * (i as u64 + 1)))
        .collect();
    for (i, hours) in [300, 190, 200, 400, 168, 720, 0, 240, 240]
        .iter()
        .enumerate()
    {
        items[i]["LastUsedAt"] = json!(chrono::DateTime::from_timestamp_millis(
            NOW - hours * 3_600_000
        )
        .unwrap()
        .to_rfc3339());
    }
    items[1]["Type"] = json!("source.local");
    items[1][" Parents"] = json!(["A"]);
    items[2]["Parents"] = json!(["A"]);
    items[4]["Parents"] = json!(["D"]);
    items[5]["Type"] = json!("exec.cachemount");
    items[6]["LastUsedAt"] = Value::Null;
    items[7]["Shared"] = json!(true);
    items[8]["InUse"] = json!(true);
    items.push(items[1].clone());
    let first = cache_group(json!(items));
    assert_eq!(
        review(&first),
        [("cache:B", 200), ("cache:A", 100), ("cache:C", 300)]
    );
    assert_eq!(first["rows"].as_array().unwrap().len(), 9);
    assert_eq!(first["rows"][0]["parents"], json!(["cache:A"]));
    assert!(!first.to_string().contains("private-command"));
    items[4]["LastUsedAt"] = json!("2024-12-24T23:59:59Z");
    assert_eq!(
        review(&cache_group(json!(items))),
        [
            ("cache:B", 200),
            ("cache:D", 400),
            ("cache:A", 100),
            ("cache:C", 300),
            ("cache:E", 500)
        ]
    );
    items[6]["Parents"] = json!(["B"]);
    assert_eq!(
        review(&cache_group(json!(items))),
        [("cache:D", 400), ("cache:C", 300), ("cache:E", 500)]
    );
}

#[test]
fn parent_spelling_is_normalized_and_broken_graphs_stop_review() {
    let a = cache("A", 1);
    let mut b = cache("B", 2);
    b[" Parents"] = json!(["A", "A"]);
    b["Parents"] = json!(["A"]);
    b["Shared"] = json!(true);
    let mut alias = b.clone();
    alias.as_object_mut().unwrap().remove(" Parents");
    for minor in [51, 52, 56] {
        let df = json!({"BuildCache":[a,b,alias],"BuildCacheUsage":{"TotalCount":2,"Items":[a,b,alias]}});
        let group = &report(minor, df)[3];
        assert!(group["warning"].is_null());
        assert_eq!(group["rows"][0]["parents"], json!(["cache:A"]));
        assert!(review(group).is_empty());
    }
    let mut cycle = a.clone();
    cycle["Parents"] = json!(["B"]);
    let mut bad = b.clone();
    bad["Parents"] = json!([]);
    for items in [
        json!([cycle, b]),
        json!([b]),
        json!([a, bad]),
        json!([a, cache("A", 2)]),
    ] {
        let mut items = items;
        items
            .as_array_mut()
            .unwrap()
            .push(cache("independent", 100));
        let group = cache_group(items);
        assert!(group["warning"].is_string() && review(&group).is_empty());
    }
    for invalid in [json!(["A"]), Value::Null, json!(17)] {
        let mut item = a.clone();
        item["Parents"] = invalid;
        assert!(cache_group(json!([item]))["warning"].is_string());
    }
}

#[test]
fn invalid_evidence_protects_ancestors_and_does_not_protect_siblings() {
    for (field, value) in [
        ("LastUsedAt", json!("2025-01-01T00:00:00.000001Z")),
        ("LastUsedAt", json!("0001-01-01T00:00:00Z")),
        ("CreatedAt", json!("2024-12-02T00:00:00Z")),
        ("Type", json!("other")),
        ("Size", json!(-1)),
        ("InUse", Value::Null),
        ("Shared", Value::Null),
        ("Mutable", json!(true)),
        ("Type", json!("internal")),
        ("Type", json!("frontend")),
    ] {
        let mut child = cache("B", 1);
        child["Parents"] = json!(["A"]);
        child[field] = value;
        let mut sibling = cache("C", 2);
        sibling["Parents"] = json!(["A"]);
        let group = cache_group(json!([cache("A", 3), child, sibling]));
        assert_eq!(review(&group), [("cache:C", 2)], "{field}");
    }
}

#[test]
fn deep_chain_is_complete_and_iterative() {
    let mut items: Vec<_> = (0..10_000)
        .map(|i| {
            let mut item = cache(&i.to_string(), 1);
            if i > 0 {
                item["Parents"] = json!([(i - 1).to_string()]);
            }
            item
        })
        .collect();
    items[9999]["InUse"] = json!(true);
    let group = cache_group(Value::Array(items));
    let rows = group["rows"].as_array().unwrap();
    assert!(group["warning"].is_null());
    assert_eq!(rows.len(), 10_000);
    assert!(rows.iter().all(|r| r["state"] == "protected"));
}

fn image(c: char, count: i64) -> Value {
    json!({"Id": format!("sha256:{}",c.to_string().repeat(64)),
        "Containers":count, "Size":80, "SharedSize":25,"RepoTags":[],"RepoDigests":[],
        "Labels":{"secret-label":"secret-content"}})
}

#[test]
fn only_verified_unreferenced_dangling_images_without_names_are_reviewed() {
    let mut tags = image('a', 0);
    tags["RepoTags"] = json!(["test:v1", "test:v2"]);
    tags["SharedSize"] = json!(81);
    let mut digest = image('b', 0);
    digest["RepoTags"] = json!([format!("test@sha256:{}", "f".repeat(64))]);
    digest["SharedSize"] = json!(-1);
    let mut platform = image('c', 0);
    platform["Manifests"] = json!([{"ID":"other"}]);
    let mut candidate = image('d', 0);
    candidate["RepoTags"] = json!(["<none>:<none>"]);
    let mut pulled = image('e', 0);
    pulled["RepoDigests"] = json!([format!("test@sha256:{}", "e".repeat(64))]);
    let df =
        json!({"Images":[tags,tags,digest,platform,candidate,pulled,image('f',2)],"Containers":[]});
    let result = summarize(
        51,
        NOW,
        &df,
        &json!([]),
        &df["Images"],
        &HashMap::new(),
        None,
    );
    let rows = &result[0]["rows"];
    assert_eq!(rows.as_array().unwrap().len(), 6);
    assert!(rows[0]["uniqueBytes"].is_null() && rows[1]["uniqueBytes"].is_null());
    assert_eq!(rows[0]["state"], "protected");
    assert!(rows[1]["detail"].as_str().unwrap().contains("摘要"));
    assert_eq!(rows[2]["state"], "unknown");
    assert_eq!(rows[2]["unreferenced"], false);
    assert_eq!(rows[3]["uniqueBytes"], 55);
    assert_eq!(rows[3]["dangling"], true);
    assert_eq!(rows[4]["state"], "protected");
    assert_eq!(rows[5]["unreferenced"], false);
    assert_eq!(review(&result[0]).len(), 1);
    let failed = summarize(
        51,
        NOW,
        &df,
        &json!([]),
        &Value::Null,
        &HashMap::new(),
        None,
    );
    assert!(failed[0]["warning"].is_string());
    assert_eq!(failed[0]["rows"][3]["state"], "unknown");
    assert!(review(&failed[0]).is_empty());
    assert_eq!(report(51, df)[0]["rows"][3]["state"], "protected");
}

#[test]
fn exited_containers_count_once_and_sensitive_data_stays_out_of_report() {
    let id = "a".repeat(64);
    let image = image('e', 1);
    let mounted = json!({"Type":"volume","Name":"data","Driver":"local","Source":"/secret/data"});
    let container = json!({
        "Id":id,"Names":["/web"],"ImageID":image["Id"],"State":"exited",
        "Command":"secret-command", "Env":["secret-env"],
        "SizeRw":4,"SizeRootFs":1024,"Created":1,
        "Mounts":[mounted,mounted,{"Type":"bind","Source":"/secret/bind"}],
        "Labels":{"com.docker.compose.project":"shop","com.docker.compose.service":"api",
                  "com.docker.compose.project.working_dir":"/secret/worktree","other":"secret-value"}
    });
    let df = json!({
        "Images":[image], "Containers":[container], "BuildCache":[],
        "Volumes":[{"Name":"data","Driver":"local","UsageData":{"RefCount":1,"Size":10}},
                   {"Name":"db","Driver":"local","Mountpoint":"/secret/mount","UsageData":{"RefCount":0,"Size":50}},
                   {"Name":"unknown","Driver":"local","UsageData":{"RefCount":-1,"Size":-1}}]
    });
    let times = HashMap::from([(id, "2024-12-31T16:00:00+08:00".to_owned())]);
    let result = summarize(51, NOW, &df, &df["Containers"], &json!([]), &times, None);
    assert!(!result.to_string().contains("secret"));
    assert_eq!(result[0]["rows"][0]["refs"], 1);
    assert_eq!(result[0]["rows"][0]["state"], "protected");
    let row = &result[1]["rows"][0];
    assert_eq!(row["bytes"], 4);
    assert_eq!(row["at"], NOW - 16 * 3_600_000);
    assert_eq!(row["refs"], 3);
    assert_eq!(row["project"], "shop / api");
    let volumes = &result[2]["rows"];
    assert_eq!(volumes[0]["refs"], 1);
    assert_eq!(volumes[1]["unreferenced"], true);
    assert_eq!(volumes[1]["state"], "protected");
    assert_eq!(volumes[2]["state"], "unknown");
    assert!(volumes[2]["bytes"].is_null());
    let mut changed = container;
    changed["Mounts"] = Value::Null;
    changed["Labels"]["com.docker.compose.project"] = json!("unrelated");
    let result = summarize(
        51,
        NOW,
        &df,
        &json!([changed]),
        &json!([]),
        &HashMap::new(),
        None,
    );
    assert_eq!(result[0]["rows"][0]["refs"], 1);
    assert!(result[1]["rows"][0]["project"].is_null());
    assert!(result[1]["rows"][0]["at"].is_null());
    assert_eq!(result[1]["rows"][0]["state"], "unknown");
    assert_eq!(result[2]["rows"][1]["unreferenced"], false);
    assert_eq!(result[2]["rows"][1]["state"], "unknown");
}

#[test]
fn missing_or_inconsistent_all_state_inventory_never_implies_zero_references() {
    let image = image('a', 0);
    let df = json!({"Images":[image],"Containers":[],
        "Volumes":[{"Name":"db","Driver":"local","UsageData":{"Size":20,"RefCount":0}}]});
    for list in [
        Value::Null,
        json!([{"Id":"b".repeat(64),"ImageID":image["Id"],"State":"exited","Mounts":[]}]),
    ] {
        let result = summarize(51, NOW, &df, &list, &df["Images"], &HashMap::new(), None);
        for group in [&result[0], &result[2]] {
            assert_eq!(group["rows"][0]["state"], "unknown");
            assert_eq!(group["rows"][0]["unreferenced"], false);
            assert!(group["warning"].is_string());
        }
    }
}

#[test]
fn exit_order_uses_only_valid_finished_at_and_conflicting_counts_stay_unknown() {
    let image = image('e', 0);
    let mut list = Vec::new();
    for id in ["a", "b", "c"] {
        list.push(
            json!({"Id":id.repeat(64),"State":"exited", "ImageID":image["Id"],
            "Mounts":[{"Type":"volume","Name":"data","Driver":"local"}],
            "Names":[format!("/{id}")], "Created":1, "SizeRootFs":1024}),
        );
    }
    let df = json!({"Images":[image], "Containers":list,
        "Volumes":[{"Name":"data","Driver":"local","UsageData":{"RefCount":0,"Size":10}}]});
    let times = HashMap::from([
        ("a".repeat(64), "2025-01-01T00:00:01Z".to_owned()),
        ("b".repeat(64), "2024-12-31T12:00:00Z".to_owned()),
        ("c".repeat(64), "2024-12-30T12:00:00Z".to_owned()),
    ]);
    let result = summarize(51, NOW, &df, &df["Containers"], &df["Images"], &times, None);
    let rows = &result[1]["rows"];
    assert_eq!(rows[0]["name"], "c");
    assert_eq!(rows[1]["name"], "b");
    assert_eq!(rows[2]["name"], "a");
    assert!(rows[2]["at"].is_null() && rows[2]["bytes"].is_null());
    for group in [&result[0], &result[2]] {
        assert_eq!(group["rows"][0]["state"], "unknown");
        assert_eq!(group["rows"][0]["unreferenced"], false);
    }
}

#[test]
fn contradictory_usage_or_dangling_evidence_blocks_review() {
    let item = image('c', 0);
    for (field, value) in [
        ("Containers", json!(1)),
        (
            "Descriptor",
            json!({"mediaType":"application/vnd.oci.image.index.v1+json","digest":item["Id"]}),
        ),
    ] {
        let mut other = item.clone();
        other[field] = value;
        let df = json!({"Images":[item],"Containers":[]});
        let result = summarize(
            51,
            NOW,
            &df,
            &json!([]),
            &json!([other]),
            &HashMap::new(),
            None,
        );
        assert_eq!(result[0]["rows"][0]["state"], "unknown");
        assert_eq!(result[0]["rows"][0]["unreferenced"], false);
    }
    let df = json!({
        "BuildCacheUsage":{"Items":[cache("A",42)],"TotalCount":1,"ActiveCount":1,"TotalSize":42},
        "VolumeUsage":{"TotalCount":2,"Items":[{"Name":"database","Driver":"local","UsageData":{"RefCount":0,"Size":12}}]},"ContainerUsage":{}
    });
    let result = report(56, df);
    assert!(review(&result[3]).is_empty());
    assert_eq!(result[2]["rows"][0]["unreferenced"], false);
}
