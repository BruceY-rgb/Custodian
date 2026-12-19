//! Disposable macOS experiment driven by experiments/scan-review/mole_probe.py.
//! Mole observations can only narrow the engine's inventory. No path-based execution API.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    use custodian_engine::{cargo_check, Engine};
    use custodian_platform::NativePlatform;
    use serde_json::{json, Value};
    use std::{
        collections::BTreeSet,
        env, fs,
        io::{self, Write},
        path::PathBuf,
        sync::Arc,
    };

    fn emit(row: Value) {
        println!("{row}");
        io::stdout().flush().unwrap();
    }

    let home = env::current_dir().unwrap().canonicalize().unwrap();
    assert_eq!(home.parent().unwrap().to_str(), Some("/private/tmp"));
    assert!(home
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("mole-qa-"));
    for (var, dir) in [
        ("HOME", ""),
        ("CODEX_HOME", "codex"),
        ("CLAUDE_CONFIG_DIR", "claude"),
    ] {
        assert_eq!(PathBuf::from(env::var_os(var).unwrap()), home.join(dir));
    }
    let db = home.join("db");
    fs::create_dir(&db).unwrap();
    let bin = PathBuf::from(env::args_os().nth(1).unwrap());
    let platform = Arc::new(NativePlatform::default());
    let projects = home.join("Projects");
    // cargo_check refuses an existing target. Only the new outputs below may ever move.
    for name in ["move", "changed", "keep"] {
        let root = projects.join(name);
        assert_eq!(root.canonicalize().unwrap(), root);
        cargo_check(platform.as_ref(), &db, &root, &bin).unwrap();
    }
    emit(json!("ready"));
    let mut line = String::new();
    if io::stdin().read_line(&mut line).unwrap() == 0 {
        return;
    }
    let hints: BTreeSet<String> = serde_json::from_str(&line).unwrap();

    let open = || Engine::open(&db, platform.clone()).unwrap();
    let mut engine = open();
    let w = engine
        .scan_workspace(vec!["Codex".into(), "Claude Code".into()])
        .unwrap();
    let report = engine
        .scan_recommendations(&w["scans"][0], &|| Ok(()))
        .unwrap();
    let mut eligible = BTreeSet::new();
    let mut selected = Vec::new();
    for row in report["items"].as_array().unwrap() {
        if row["selectable"] != true {
            continue;
        }
        let path = PathBuf::from(row["root"].as_str().unwrap()).join(row["path"].as_str().unwrap());
        let rel = path.strip_prefix(&home).unwrap().to_str().unwrap();
        eligible.insert(rel.to_owned());
        if hints.contains(rel) && matches!(rel, "Projects/move/target" | "Projects/changed/target")
        {
            assert!(row["provenance"].is_string());
            selected.push(row["id"].as_str().unwrap().to_owned());
        }
    }
    let matched: Vec<_> = eligible.intersection(&hints).collect();
    emit(json!({"eligible":eligible, "matched":matched}));
    assert_eq!(matched.len(), 3);
    assert!(matched.iter().any(|s| s.as_str() == "Projects/keep/target"));
    assert_eq!(selected.len(), 2);
    let inventory = report["id"].as_str().unwrap().to_owned();
    assert!(engine
        .preview_project(inventory.clone(), vec!["Projects/notes/target".into()])
        .is_err());
    let plan = engine.preview_project(inventory, selected).unwrap();
    let key = plan["id"].as_str().unwrap().to_owned();
    let note = projects.join("changed/target/after-preview.txt");
    fs::File::create_new(&note)
        .unwrap()
        .write_all(b"keep me")
        .unwrap();
    let result = engine.execute_project(key.clone()).unwrap();
    let repeated = engine.execute_project(key).unwrap();
    let receipts = result["receipts"].as_array().unwrap();
    let moved = projects.join("move/target");
    let receipt = receipts.iter().find(|r| r["path"] == json!(moved)).unwrap();
    assert_eq!(receipt["status"], "已移入废纸篓");
    let id = receipt["id"].as_str().unwrap().to_owned();
    drop(engine);
    emit(json!("moved"));
    // The independent observer verifies the actual system Trash location before undo.
    line.clear();
    io::stdin().read_line(&mut line).unwrap();
    let mut reopened = open();
    fs::create_dir(&moved).unwrap();
    fs::write(moved.join("new"), "collision").unwrap();
    let blocked = reopened.restore_project(id.clone()).is_err();
    assert_eq!(fs::read(moved.join("new")).unwrap(), b"collision");
    fs::rename(&moved, home.join("collision")).unwrap();
    let restored = reopened.restore_project(id).unwrap();
    assert_eq!(restored["status"], "已恢复");
    assert!(blocked);
    assert_eq!(receipts.len(), 2);
    assert!(receipts
        .iter()
        .any(|r| r["path"] == json!(note.parent()) && r["status"] == "已跳过"));
    let ids = |rows: &Value| {
        rows["receipts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(repeated["receipts"].as_array().unwrap().len(), 2);
    assert_eq!(ids(&result), ids(&repeated));
    emit(json!("restored"));
}
