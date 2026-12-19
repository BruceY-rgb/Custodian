use super::{image, summarize, NOW};
use serde_json::{json, Value};
use std::collections::HashMap;

const LABEL: &str = "com.docker.compose.project";

fn fixture() -> Value {
    let image = image('e', 2);
    let mount = json!({"Type":"volume","Driver":"local","Name":"data","Source":"/secret"});
    let container = |id: &str, state: &str, project: &str| {
        json!({
            "Id":id.repeat(64),"State":state,"ImageID":image["Id"],"SizeRw":4,
            "Mounts":[mount,mount,{"Type":"bind","Source":"/secret/bind"}],
            "Labels":{LABEL:project,"com.docker.compose.service":"api","com.docker.compose.project.working_dir":"/secret"}
        })
    };
    json!({
        "Images":[image],
        "Containers":[container("a","exited","shop"),container("b","running","api-test_2")],
        "Volumes":[{"Name":"data","Driver":"local","UsageData":{"RefCount":2,"Size":32}}]
    })
}

fn read(df: &Value, containers: &Value) -> Value {
    let times = HashMap::from([("a".repeat(64), "2024-12-01T00:00:00Z".into())]);
    summarize(51, NOW, df, containers, &json!([]), &times, None)
}

#[test]
fn running_and_exited_references_share_one_row_and_mounts_do_not_duplicate_edges() {
    let df = fixture();
    let result = read(&df, &df["Containers"]);
    assert!(!result.to_string().contains("secret"));
    let containers = &result[1]["rows"];
    assert_eq!(containers[0]["containerState"], "exited");
    assert_eq!(containers[1]["containerState"], "running");
    assert_eq!(containers[0]["projectNames"], json!(["shop"]));
    assert_eq!(containers[0]["project"], "shop / api");
    for kind in [0, 2] {
        let rows = result[kind]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["projectEvidence"], "shared");
        assert_eq!(rows[0]["projectNames"], json!(["api-test_2", "shop"]));
        assert_eq!(
            rows[0]["refKeys"],
            json!([containers[0]["key"], containers[1]["key"]])
        );
    }
    for row in containers.as_array().unwrap() {
        assert_eq!(row["projectEvidence"], "label");
        assert_eq!(
            row["refKeys"],
            json!([result[0]["rows"][0]["key"], result[2]["rows"][0]["key"]])
        );
    }
}

#[test]
fn sole_project_requires_verified_label_or_unanimous_users() {
    let mut df = fixture();
    df["Containers"][1]["Labels"][LABEL] = json!("shop");
    df["Volumes"][0]["Labels"][LABEL] = json!("shop");
    let result = read(&df, &df["Containers"]);
    assert_eq!(result[0]["rows"][0]["projectEvidence"], "reference");
    assert_eq!(result[2]["rows"][0]["projectEvidence"], "label");
    for kind in [0, 2] {
        assert_eq!(result[kind]["rows"][0]["projectNames"], json!(["shop"]));
    }
    for conflicting in [json!("other"), json!("../secret"), json!(null)] {
        df["Volumes"][0]["Labels"][LABEL] = conflicting;
        let result = read(&df, &df["Containers"]);
        assert_eq!(result[2]["rows"][0]["projectNames"], json!([]));
        assert_eq!(result[2]["rows"][0]["projectEvidence"], "unknown");
    }
    df["Volumes"][0]["Labels"][LABEL] = json!("shop");
    for unknown in [
        json!({}),
        json!({LABEL:"-invalid"}),
        json!({LABEL:"/secret"}),
    ] {
        df["Containers"][1]["Labels"] = unknown;
        let result = read(&df, &df["Containers"]);
        for kind in [0, 2] {
            let row = &result[kind]["rows"][0];
            assert_eq!(row["projectEvidence"], "unknown");
            assert_eq!(row["refKeys"].as_array().unwrap().len(), 2);
        }
    }
}

#[test]
fn unreferenced_resources_need_direct_evidence_never_name_guesses() {
    let df = json!({"Images":[image('a',0)],"Containers":[],"Volumes":[
        {"Driver":"local","Name":"shop_data","UsageData":{"RefCount":0}},
        {"Driver":"local","Name":"store","UsageData":{"RefCount":0},"Labels":{LABEL:"shop"}}]});
    let result = read(&df, &df["Containers"]);
    let volumes = &result[2]["rows"];
    assert_eq!(volumes[0]["projectEvidence"], "unknown");
    assert_eq!(volumes[1]["projectEvidence"], "label");
    assert_eq!(volumes[1]["projectNames"], json!(["shop"]));
    assert_eq!(volumes[1]["refKeys"], json!([]));
}

#[test]
fn changing_inventory_and_disputed_counts_never_produce_guessed_edges() {
    let mut df = fixture();
    let mut other = df["Containers"].clone();
    other[0]["Labels"][LABEL] = json!("changed");
    let result = read(&df, &other);
    for kind in [0, 1, 2] {
        assert_eq!(result[kind]["rows"][0]["projectEvidence"], "unknown");
    }
    other[0]["State"] = json!("paused");
    let result = read(&df, &other);
    assert!(result[1]["rows"][0]["containerState"].is_null());
    for kind in [0, 1, 2] {
        assert!(result[kind]["rows"][0]["refKeys"].is_null());
    }
    df["Volumes"][0]["UsageData"]["RefCount"] = json!(0);
    let result = read(&df, &df["Containers"]);
    assert!(result[2]["rows"][0]["refKeys"].is_null());
    assert_eq!(result[2]["rows"][0]["projectEvidence"], "unknown");
    assert!(result[1]["rows"][1]["refKeys"].is_null());
    assert_eq!(result[0]["rows"][0]["refKeys"].as_array().unwrap().len(), 2);
}

#[test]
fn conflicting_image_labels_keep_counts_without_assigning_the_image() {
    let mut img = image('a', 0);
    img["Labels"][LABEL] = json!("shop");
    let df = json!({"Images":[img],"Containers":[],"Volumes":[]});
    img["Labels"][LABEL] = json!("other");
    let report = summarize(
        51,
        NOW,
        &df,
        &json!([]),
        &json!([img]),
        &HashMap::new(),
        None,
    );
    let row = &report[0]["rows"][0];
    assert_eq!(row["refKeys"], json!([]));
    assert_eq!(row["projectEvidence"], "unknown");
    assert_eq!(row["projectNames"], json!([]));
}

#[test]
fn unconfirmed_exit_is_not_a_project_exit() {
    let df = fixture();
    let result = summarize(
        51,
        NOW,
        &df,
        &df["Containers"],
        &json!([]),
        &HashMap::new(),
        None,
    );
    let row = &result[1]["rows"][0];
    assert!(row["containerState"].is_null());
    assert_eq!(row["detail"], "状态未核实");
    assert_eq!(row["projectEvidence"], "unknown");
    assert!(result[0]["rows"][0]["refKeys"].is_null());
}
