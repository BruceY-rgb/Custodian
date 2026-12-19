//! Read-only bridge for experiments/scan-review. Only accept the generated profile.
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use serde_json::json;
use std::{env, path::PathBuf, sync::Arc, time::Instant};

fn main() {
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    assert_eq!(home, env::current_dir().unwrap());
    assert!(home.starts_with(env::temp_dir().canonicalize().unwrap()));
    assert!(home
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("review-"));
    assert_eq!(env::var_os("CODEX_HOME").unwrap(), home.join("codex"));
    assert_eq!(
        env::var_os("CLAUDE_CONFIG_DIR").unwrap(),
        home.join("claude")
    );
    let mut e = Engine::open(&home.join("db"), Arc::new(NativePlatform::default())).unwrap();
    for pass in 0..2 {
        let start = Instant::now();
        let mut scope = vec!["Codex".into(), "Claude Code".into(), "Gemini CLI".into()];
        if let Ok(request) = env::var("CUSTODIAN_PROBE_TOOLS") {
            if request != "1" {
                scope.clear();
            }
            scope.extend(
                e.workspace().unwrap()["sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|s| {
                        s["name"]
                            .as_str()
                            .filter(|n| {
                                request == "1"
                                    && (n.ends_with("缓存")
                                        || n.ends_with("日志")
                                        || n.ends_with("过期扩展"))
                                    || **n == request
                            })
                            .map(String::from)
                    }),
            );
        }
        let w = e.scan_workspace(scope).unwrap();
        let scan = &w["scans"][0];
        let p = e.scan_recommendations(scan, &|| Ok(())).unwrap();
        let us = start.elapsed().as_micros();
        let rows: Vec<_> = scan["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                json!([
                    r["source"],
                    r["projectPath"],
                    r["cwdFromHeader"],
                    r["projectConflict"]
                ])
            })
            .collect();
        let observations: Vec<_> = p["observed"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| json!([r["kind"], r["root"], r["ports"]]))
            .collect();
        println!(
            "{}",
            json!({"us":us,"reuse":p["verification"], "rows":rows,"items":p["items"],"warnings":p["warnings"],
            "editorNotices":p["editorNotices"],"kept":p["retained"],"observations":observations,"unverified":scan["unverified"].as_array().map(Vec::len)})
        );
        if pass == 0 && env::var_os("CUSTODIAN_PROBE_PAUSE").is_some() {
            use std::io::{self, Write};
            io::stdout().flush().unwrap();
            io::stdin().read_line(&mut String::new()).unwrap();
        }
    }
}
