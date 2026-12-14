#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
use custodian_baseline::Baseline;
use custodian_engine::Engine;
use custodian_platform::NativePlatform;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::OpenOptions,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{
    menu::Menu, tray::TrayIconBuilder, AppHandle, Emitter, Manager, RunEvent, WebviewWindowBuilder,
    WindowEvent,
};

type Result<T> = std::result::Result<T, String>;
struct Host {
    engine: Mutex<Engine>,
    scan: Mutex<Option<(String, Arc<AtomicBool>)>>,
    baseline: Baseline,
    background: AtomicBool,
    data: PathBuf,
    scheduler_error: Mutex<Option<String>>,
}
impl Host {
    fn lifecycle(&self, open: bool) {
        self.baseline.window_open.store(open, Ordering::Release);
        let event = json!({"event":if open {"opened"}else{"destroyed"},"at":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),"pid":std::process::id()});
        if let Err(e) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.data.join("window-events.jsonl"))
            .and_then(|mut f| writeln!(f, "{event}"))
        {
            eprintln!("window evidence: {e}")
        }
    }
}
fn data_dir(base: PathBuf) -> Result<PathBuf> {
    match std::env::var("CUSTODIAN_RUN_ID") {
        Ok(id) => Ok(base.join("runs").join(
            uuid::Uuid::parse_str(&id)
                .map_err(|_| "CUSTODIAN_RUN_ID requires a UUID")?
                .to_string(),
        )),
        Err(std::env::VarError::NotPresent) => Ok(base),
        Err(e) => Err(e.to_string()),
    }
}
#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Request {
    CancelInventory {
        scan_id: String,
    },
    ProjectInventory {
        root: String,
        scan_id: String,
    },
    PreviewProject {
        inventory_id: String,
        ids: Vec<String>,
    },
    ExecuteProject {
        preview_id: String,
    },
    RestoreProject {
        receipt_id: String,
    },
    ProjectReceipts,
    #[cfg(target_os = "macos")]
    WatchProject {
        root: String,
    },
    #[cfg(target_os = "macos")]
    CheckWatches,
    PauseWatches {
        paused: bool,
    },
    RevokeWatch {
        watch_id: String,
    },
    Workspace,
    ScanWorkspace {
        scope: Vec<String>,
        scan_id: String,
        #[serde(default)]
        recommendations: bool,
    },
    Snapshot,
    PrepareFixture,
    Scan,
    StartServices,
    Preview {
        ids: Vec<String>,
        method: Option<String>,
    },
    HistoryOptions {
        row_path: String,
    },
    PreviewHistory {
        row_path: String,
        method: String,
    },
    ExecuteHistory {
        preview_id: String,
    },
    RestoreHistory {
        receipt_id: String,
    },
    Execute {
        preview_id: String,
    },
    Restore {
        receipt_id: String,
    },
    Locate {
        receipt_id: String,
    },
    SetBackground {
        enabled: bool,
    },
    QueueRule {
        delay_seconds: u64,
    },
    SetSource {
        source: String,
        enabled: bool,
    },
    ReviewRule {
        source: String,
    },
    CloseWindow,
    PrepareBaseline,
    RunBaseline,
}
// Synchronous command keeps AppKit's modal panel on the UI thread.
#[tauri::command]
fn choose_project() -> Result<Option<String>> {
    #[cfg(target_os = "macos")]
    return custodian_platform::choose_project();
    #[cfg(not(target_os = "macos"))]
    Err("本平台请从列表选择项目".into())
}

#[tauri::command]
async fn workbench(app: AppHandle, request: Request) -> Result<Value> {
    if matches!(request, Request::CloseWindow) {
        app.get_webview_window("main")
            .ok_or("窗口已关闭")?
            .close()
            .map_err(|e| e.to_string())?;
        return Ok(Value::Null);
    }
    tauri::async_runtime::spawn_blocking(move || {
        let host = app.state::<Arc<Host>>();
        match request {
            Request::CancelInventory { scan_id } => {
                if let Some((id, cancel)) = host.scan.lock().map_err(|_| "扫描器不可用")?.as_ref()
                {
                    if *id == scan_id {
                        cancel.store(true, Ordering::Release);
                    }
                }
                return Ok(Value::Null);
            }
            Request::ProjectInventory { ref scan_id, .. }
            | Request::ScanWorkspace { ref scan_id, .. } => {
                let current = scan_id.clone();
                let cancel = Arc::new(AtomicBool::new(false));
                {
                    let mut slot = host.scan.lock().map_err(|_| "扫描器不可用")?;
                    if slot.is_some() {
                        return Err("还有项目正在扫描，请稍后重试".into());
                    }
                    *slot = Some((scan_id.clone(), cancel.clone()));
                }
                let result = host
                    .engine
                    .lock()
                    .map_err(|_| "执行器不可用".to_string())
                    .and_then(|mut engine| {
                        let check = || -> Result<()> {
                            if cancel.load(Ordering::Acquire) {
                                Err("已取消扫描，未修改项目".into())
                            } else {
                                Ok(())
                            }
                        };
                        // Display only. A closed window must not fail the scan.
                        let progress = |mut value: Value| {
                            value["scanId"] = json!(current);
                            let _ = app.emit_to("main", "scan-progress", value);
                        };
                        match request {
                            Request::ProjectInventory { root, .. } => {
                                engine.project_inventory_checked(root, &check)
                            }
                            Request::ScanWorkspace {
                                scope,
                                recommendations,
                                ..
                            } => {
                                let mut workspace =
                                    engine.scan_workspace_checked(scope, &check, &progress)?;
                                // Only the native scan may supply the roots. Plans never enter scan history.
                                if recommendations && cfg!(target_os = "macos") {
                                    match engine.scan_recommendations_with(
                                        &workspace["scans"][0],
                                        &check,
                                        &progress,
                                    ) {
                                        Ok(plan) => workspace["recommendations"] = plan,
                                        Err(e) => workspace["recommendationError"] = json!(e),
                                    }
                                }
                                Ok(workspace)
                            }
                            _ => unreachable!(),
                        }
                    });
                host.scan.lock().map_err(|_| "扫描器不可用")?.take();
                return result;
            }
            Request::PrepareBaseline => {
                host.baseline.prepare()?;
                return Ok(Value::Null);
            }
            Request::RunBaseline => {
                if cfg!(windows) && !host.background.load(Ordering::Acquire) {
                    return Err("请先启用关窗后台运行".into());
                }
                host.baseline.start()?;
                return Ok(Value::Null);
            }
            _ => {}
        }
        let mut engine = host.engine.lock().map_err(|_| "执行器不可用")?;
        match request {
            Request::PreviewProject { inventory_id, ids } => {
                engine.preview_project(inventory_id, ids)
            }
            Request::ExecuteProject { preview_id } => engine.execute_project(preview_id),
            Request::RestoreProject { receipt_id } => engine.restore_project(receipt_id),
            #[cfg(target_os = "macos")]
            Request::WatchProject { root } => engine.watch_project(root),
            #[cfg(target_os = "macos")]
            Request::CheckWatches => engine.check_watches(),
            Request::PauseWatches { paused } => engine.pause_watches(paused),
            Request::RevokeWatch { watch_id } => engine.revoke_watch(&watch_id),
            Request::ProjectReceipts => engine.project_receipts(),
            Request::Workspace => engine.workspace(),
            Request::Snapshot => {
                let mut s = engine.state()?;
                let history = engine.history_receipts()?;
                if let (Some(receipts), Some(extra)) =
                    (s["receipts"].as_array_mut(), history.as_array())
                {
                    receipts.extend(extra.iter().cloned());
                    receipts.sort_by_key(|r| std::cmp::Reverse(r["at"].as_i64().unwrap_or(0)));
                }
                s["watches"] = engine.watch_status()?;
                s["platform"] = json!(std::env::consts::OS);
                s["baseline"] = host.baseline.state();
                s["schedulerError"] = json!(*host.scheduler_error.lock().unwrap());
                Ok(s)
            }
            Request::PrepareFixture => engine.create_fixture(),
            Request::Scan => engine.scan(),
            Request::StartServices => engine.start_services(),
            Request::Preview { ids, method } => {
                engine.preview_with_method(ids, method.as_deref().unwrap_or("recycle"))
            }
            Request::HistoryOptions { row_path } => engine.history_options(&row_path),
            Request::PreviewHistory { row_path, method } => {
                engine.preview_history(&row_path, &method)
            }
            Request::ExecuteHistory { preview_id } => engine.execute_history(&preview_id),
            Request::RestoreHistory { receipt_id } => engine.restore_history(&receipt_id),
            Request::Execute { preview_id } => engine.execute(&preview_id),
            Request::Restore { receipt_id } => engine.restore(&receipt_id),
            Request::Locate { receipt_id } => engine.locate(&receipt_id),
            Request::SetBackground { enabled } => {
                let result = engine.set_background(enabled)?;
                host.background.store(enabled, Ordering::Release);
                Ok(result)
            }
            Request::QueueRule { delay_seconds } => engine.queue_rule(delay_seconds),
            Request::SetSource { source, enabled } => engine.set_source(&source, enabled),
            Request::ReviewRule { source } => engine.review_source(&source),
            _ => unreachable!(),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}
fn reopen(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
    } else {
        let cfg = &app.config().app.windows[0];
        WebviewWindowBuilder::from_config(app, cfg)?.build()?;
        app.state::<Arc<Host>>().lifecycle(true);
    }
    Ok(())
}
fn show(app: &AppHandle) {
    if let Err(e) = reopen(app) {
        eprintln!("open window: {e}")
    }
}
fn init_host(data: &Path) -> Result<Arc<Host>> {
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let engine = Engine::open(data, Arc::new(NativePlatform::default()))?;
    let background = engine.state()?["background"].as_bool().unwrap_or(false);
    Ok(Arc::new(Host {
        engine: Mutex::new(engine),
        scan: Mutex::new(None),
        baseline: Baseline::open(data),
        data: data.into(),
        background: AtomicBool::new(background),
        scheduler_error: Mutex::new(None),
    }))
}
fn main() {
    if let Some(code) = custodian_platform::dispatch_fixture_service() {
        std::process::exit(code)
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .invoke_handler(tauri::generate_handler![workbench, choose_project])
        .setup(|app| {
            let data = data_dir(app.path().app_local_data_dir()?)?;
            let host = init_host(&data)?;
            host.lifecycle(true);
            app.manage(host.clone());
            let menu = Menu::with_items(
                app,
                &[
                    &tauri::menu::MenuItem::with_id(
                        app,
                        "open",
                        "打开 Custodian",
                        true,
                        None::<&str>,
                    )?,
                    &tauri::menu::MenuItem::with_id(
                        app,
                        "pause",
                        "暂停项目监控",
                        true,
                        None::<&str>,
                    )?,
                    &tauri::menu::MenuItem::with_id(
                        app,
                        "quit",
                        "退出 Custodian",
                        true,
                        None::<&str>,
                    )?,
                ],
            )?;
            TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("Custodian")
                .icon(app.default_window_icon().ok_or("应用图标缺失")?.clone())
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show(app),
                    "pause" => {
                        let host = app.state::<Arc<Host>>();
                        let result = host
                            .engine
                            .lock()
                            .map_err(|_| "执行器不可用".to_string())
                            .and_then(|mut e| e.pause_watches(true));
                        if let Err(e) = result {
                            *host.scheduler_error.lock().unwrap() = Some(e);
                        }
                        show(app);
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            #[cfg(target_os = "macos")]
            {
                let watcher = host.clone();
                thread::spawn(move || loop {
                    thread::sleep(Duration::from_secs(60));
                    if watcher.background.load(Ordering::Acquire)
                        || watcher.baseline.window_open.load(Ordering::Acquire)
                    {
                        if let Ok(mut e) = watcher.engine.try_lock() {
                            if let Err(error) = e.check_watches() {
                                *watcher.scheduler_error.lock().unwrap() = Some(error);
                            }
                        }
                    }
                });
            }
            thread::spawn(move || loop {
                thread::sleep(Duration::from_secs(1));
                if host.background.load(Ordering::Acquire) {
                    if let Ok(mut engine) = host.engine.lock() {
                        let result = engine.run_due();
                        *host.scheduler_error.lock().unwrap() = result.err();
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" && matches!(event, WindowEvent::Destroyed) {
                window.state::<Arc<Host>>().lifecycle(false);
            }
        })
        .build(tauri::generate_context!())
        .expect("无法启动 Custodian")
        .run(|app, event| match event {
            RunEvent::ExitRequested {
                code: None, api, ..
            } if app.state::<Arc<Host>>().background.load(Ordering::Acquire) => api.prevent_exit(),
            #[cfg(target_os = "macos")]
            RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => show(app),
            _ => {}
        });
}
