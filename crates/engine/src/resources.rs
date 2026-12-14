// Observations have no action IDs and never enter the executable inventory.
use super::*;

pub(super) fn annotate(
    scan: &Value,
    report: &mut Value,
    markers: &std::collections::HashMap<PathBuf, PathBuf>,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<()> {
    let mut observed = Vec::new();
    let mut warnings = Vec::new();
    let mut copies = std::collections::BTreeMap::<String, Value>::new();
    let sample = &scan["processSample"];
    let roots = report["inspectedRoots"]
        .as_array()
        .ok_or("缺少本次项目范围")?;
    for path in roots {
        check()?;
        let root = Path::new(path.as_str().ok_or("未核实项目路径")?);
        for (name, kind, reason) in [
            (
                "node_modules",
                "依赖目录",
                "保留依赖，已核实的编译缓存单独列出",
            ),
            (".venv", "开发环境", "可能包含本地配置，保留"),
            ("target", "构建目录", "可能包含调试文件，保留"),
            ("dist", "构建目录", "可能包含未备份的交付文件，保留"),
            ("build", "构建目录", "仅凭名称不能判断能否重新生成，保留"),
            ("out", "构建目录", "可能包含用户导出的文件，保留"),
            (".next", "构建目录", "可能正在提供预览，保留"),
            (".cache", "缓存目录", "未逐项确认来源，保留"),
            ("__pycache__", "缓存目录", "未逐项确认来源，保留"),
        ] {
            let filename = root.join(name);
            match filename.symlink_metadata() {
                Ok(m) if m.is_dir() => {
                    observed.push(json!({"root":root,"path":name,"kind":kind,"reason":reason}))
                }
                Ok(m) if m.is_symlink() => observed.push(
                    json!({"root":root,"path":name,"kind":"链接","reason":"未读取链接目标，保留"}),
                ),
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    warnings.push("部分目录无法读取，未计入结果。")
                }
                _ => {}
            }
        }
        let mut registrations = json!({});
        checkouts::annotate(root, &mut registrations);
        if registrations["checkoutIssue"].is_string() {
            warnings.push("部分项目副本登记不完整，全部保留。");
            continue;
        }
        for row in registrations["checkouts"]
            .as_array()
            .into_iter()
            .flatten()
            .skip(1)
        {
            check()?;
            let Some(location) = row["path"].as_str() else {
                continue;
            };
            // Only compare pointers already seen in separately scoped roots.
            // Never open the directory named by a registration.
            let link = match markers.get(Path::new(location)) {
                Some(target)
                    if !target.is_absolute()
                        || target
                            .components()
                            .any(|c| matches!(c, std::path::Component::ParentDir)) =>
                {
                    "副本使用相对路径，无法核实两边登记"
                }
                Some(target)
                    if Some(target.as_path()) == row["registration"].as_str().map(Path::new) =>
                {
                    "已核对两边的登记"
                }
                Some(_) => "登记路径不同，无法核实归属",
                None => "仅找到主项目登记",
            };
            let states = row["states"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            let details = states
                .into_iter()
                .chain([link, "未核实本地改动，保留"])
                .collect::<Vec<_>>()
                .join(" · ");
            let item = json!({"root":root,"location":location,"kind":"项目副本",
                "branch":row["branch"],"reason":details});
            copies
                .entry(location.to_owned())
                .and_modify(|prior| {
                    *prior = json!({"location":location,"kind":"项目副本",
                    "reason":"多个项目登记同一位置，归属不明，保留"});
                })
                .or_insert(item);
        }
    }
    observed.extend(copies.into_values());
    let linked = report["linkedRoots"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if !linked.is_empty() {
        warnings.push("关联的项目副本或子模块仅核对目录标记，未检查里面的文件。");
    }
    for path in linked {
        if !observed.iter().any(|item| item["location"] == *path) {
            observed.push(json!({"root":path,"location":path,"kind":"项目副本或子模块","reason":"可能含独立改动，未读取外部仓库，保留"}));
        }
    }
    let mut pids = HashSet::new();
    if sample["error"].is_string() || !sample["processes"].is_array() {
        warnings.push("无法核实项目关联的程序，使用情况未知。");
    }
    for p in sample["processes"].as_array().into_iter().flatten() {
        if (!roots.contains(&p["project"]) && !linked.contains(&p["project"]))
            || !pids.insert(&p["pid"])
        {
            continue;
        }
        let ports = p["listeningPorts"].as_array();
        let kind = if ports.is_some_and(|v| !v.is_empty()) {
            "监听服务"
        } else {
            "关联程序"
        };
        observed.push(
            json!({"root":p["project"],"kind":kind,"name":p["name"],"pid":p["pid"],"ports":ports,
          "reason":"扫描时工作目录位于项目内，无法确认是否由这个工具独占，保持运行"}),
        )
    }
    report["observed"] = json!(observed);
    if let Some(out) = report["warnings"].as_array_mut() {
        warnings.sort_unstable();
        warnings.dedup();
        out.extend(warnings.into_iter().map(Value::from));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn observations_do_not_gain_action_ids_or_assume_process_ownership() {
        let scan = json!({"processSample":{"processes":[
            {"pid":3,"name":"helper","project":"/demo/app","listeningPorts":[4001]},
            {"pid":3,"name":"helper","project":"/demo/app","listeningPorts":[4001]},
            {"pid":4,"name":"helper","project":"/other","listeningPorts":[4002]},
            {"pid":5,"name":"named-agent","project":null,"listeningPorts":[4003]},
            {"pid":6,"name":"tool","project":"/demo/app"}
        ]}});
        let mut report = json!({"inspectedRoots":[],"linkedRoots":["/demo/app"],"warnings":[]});
        annotate(&scan, &mut report, &Default::default(), &|| Ok(())).unwrap();
        let rows = report["observed"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows
            .iter()
            .all(|v| v.get("id").is_none() && v.get("selectable").is_none()));
        assert_eq!(rows[1]["ports"], json!([4001]));
        assert_eq!(rows[2]["kind"], "关联程序");
        assert!(rows[2]["ports"].is_null());
    }
}

#[cfg(test)]
mod registration_tests {
    use super::*;
    fn run(mode: &str) -> Value {
        let tmp = std::env::temp_dir().canonicalize().unwrap().join(id());
        let main = tmp.join("main");
        let checkout = tmp.join("other");
        let git = main.join(".git");
        let reg = git.join("worktrees/entry");
        for dir in [&checkout, &reg, &git.join("objects"), &git.join("refs")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(reg.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
        fs::write(reg.join("commondir"), "../..\n").unwrap();
        let alias = if mode == "alias" { "/." } else { "" };
        fs::write(
            reg.join("gitdir"),
            format!("{}{alias}/.git\n", checkout.display()),
        )
        .unwrap();
        let pointer = if mode == "relative" {
            PathBuf::from("../main/.git/worktrees/entry")
        } else {
            reg.clone()
        };
        fs::write(
            checkout.join(".git"),
            format!("gitdir: {}\n", pointer.display()),
        )
        .unwrap();
        if mode == "shape" {
            fs::write(reg.join("rebase-merge"), "bogus").unwrap();
        }
        let target = checkouts::linked_target(&checkout).unwrap();
        assert_eq!(
            checkout.join(&target).canonicalize().unwrap(),
            reg.canonicalize().unwrap()
        );
        assert_eq!(
            PathBuf::from(fs::read_to_string(reg.join("gitdir")).unwrap().trim())
                .canonicalize()
                .unwrap(),
            checkout.join(".git").canonicalize().unwrap()
        );
        let scan = json!({"processSample":{"processes":[]}});
        let mut report = json!({"inspectedRoots":[main],"linkedRoots":[checkout],"warnings":[]});
        let links = std::collections::HashMap::from([(checkout.clone(), target)]);
        annotate(&scan, &mut report, &links, &|| Ok(())).unwrap();
        let rows = report["observed"].as_array().unwrap();
        assert!(rows.iter().all(|r| r.get("id").is_none()));

        fs::remove_dir_all(tmp).unwrap();
        report["observed"].clone()
    }
    #[test]
    fn relative() {
        assert!(run("relative")[0]["reason"]
            .as_str()
            .unwrap()
            .contains("无法核实"))
    }
    #[test]
    fn alias() {
        let rows = run("alias");
        assert_eq!(rows.as_array().unwrap().len(), 1);
        assert!(rows[0]["reason"].as_str().unwrap().contains("已核对两边"))
    }
    #[test]
    fn shape() {
        assert!(!run("shape").to_string().contains("存在变基记录"))
    }
}
