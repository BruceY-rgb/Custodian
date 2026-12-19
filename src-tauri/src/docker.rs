// Session-only permission. Never enters the workspace, scheduler or database.
use super::{Host, Result};
use custodian_platform::docker::{self, Candidate, Snapshot};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const STOP: &str = "Docker 授权或扫描已失效，请重新扫描。";
const STALE: &str = "Docker 预览已失效，请重新确认。";
const BUSY: &str = "还有任务正在执行，请稍后重试。";
const PREVIEW_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Access(Mutex<Option<Session<Snapshot, Candidate>>>);

struct Session<S, C> {
    grant: String,
    engine: String,
    kept: HashSet<String>,
    scan: Option<Scan<S, C>>,
}

struct Scan<S, C> {
    id: String,
    cancel: Arc<AtomicBool>,
    keys: HashSet<String>,
    stage: Stage<S, C>,
}

// Each scan owns its cancellation signal. Replacing the grant or dropping the
// report also stops work already handed off to the blocking thread.
impl<S, C> Drop for Scan<S, C> {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

enum Stage<S, C> {
    Scanning,
    Ready {
        snapshot: Arc<S>,
        plan: Option<Plan<C>>,
    },
    Executing(String),
}

struct Plan<C> {
    id: String,
    expires: Instant,
    candidate: C,
}

impl<S, C> Session<S, C> {
    fn new() -> Self {
        Self {
            grant: uuid::Uuid::new_v4().to_string(),
            engine: String::new(),
            kept: HashSet::new(),
            scan: None,
        }
    }

    fn begin(&mut self, id: String, cancel: Arc<AtomicBool>) {
        self.scan = Some(Scan {
            id,
            cancel,
            keys: HashSet::new(),
            stage: Stage::Scanning,
        });
    }

    fn publish(
        &mut self,
        cancel: &Arc<AtomicBool>,
        report: &Value,
        engine: &str,
        snapshot: Arc<S>,
    ) -> Result<()> {
        let scan = self
            .scan
            .as_mut()
            .filter(|s| {
                Arc::ptr_eq(&s.cancel, cancel)
                    && !cancel.load(Ordering::Acquire)
                    && matches!(s.stage, Stage::Scanning)
            })
            .ok_or(STOP)?;
        if engine != self.engine {
            self.kept.clear();
            self.engine = engine.to_owned();
        }
        for group in report["groups"].as_array().ok_or(STOP)? {
            if let Some(rows) = group["rows"].as_array() {
                scan.keys.extend(
                    rows.iter()
                        .filter_map(|row| row["key"].as_str().map(str::to_owned)),
                );
            }
        }
        scan.stage = Stage::Ready {
            snapshot,
            plan: None,
        };
        Ok(())
    }

    fn keep(&mut self, id: &str, key: &str, keep: bool) -> Result<()> {
        let scan = self
            .scan
            .as_mut()
            .filter(|s| s.id == id && s.keys.contains(key))
            .ok_or(STOP)?;
        match &mut scan.stage {
            Stage::Ready { plan, .. } => *plan = None,
            Stage::Executing(_) => scan.cancel.store(true, Ordering::Release),
            Stage::Scanning => return Err(STOP.into()),
        }
        if !key.starts_with("volumes:") {
            if keep {
                self.kept.insert(key.to_owned());
            } else {
                self.kept.remove(key);
            }
        }
        Ok(())
    }

    fn prepare(
        &mut self,
        id: &str,
        key: &str,
        resolve: impl FnOnce(&S) -> Result<(C, u64)>,
    ) -> Result<Value> {
        let scan = self
            .scan
            .as_mut()
            .filter(|s| s.id == id && !s.cancel.load(Ordering::Acquire))
            .ok_or(STOP)?;
        let Stage::Ready { snapshot, plan } = &mut scan.stage else {
            return Err(STOP.into());
        };
        *plan = None;
        if !matches!(
            key.split_once(':'),
            Some(("images" | "containers" | "cache", _))
        ) || !scan.keys.contains(key)
            || self.kept.contains(key)
        {
            return Err("仅可预览本次扫描中未保留的可删除对象。".into());
        }
        // The platform resolves the exact object and its policy from the retained scan.
        let (candidate, bytes) = resolve(snapshot)?;
        let id = uuid::Uuid::new_v4().to_string();
        *plan = Some(Plan {
            id: id.clone(),
            candidate,
            expires: Instant::now() + PREVIEW_TTL,
        });
        Ok(json!({"id": id, "key": key, "bytes": bytes, "ttlSeconds": PREVIEW_TTL.as_secs()}))
    }

    fn cancel(&mut self, id: &str) -> Result<()> {
        let scan = self.scan.as_mut().ok_or(STALE)?;
        match &mut scan.stage {
            Stage::Ready { plan, .. } if plan.as_ref().is_some_and(|p| p.id == id) => *plan = None,
            Stage::Executing(active) if active == id => scan.cancel.store(true, Ordering::Release),
            _ => return Err(STALE.into()),
        }
        Ok(())
    }

    fn confirm(&mut self, id: &str, confirmed: bool, now: Instant) -> Result<(C, Arc<AtomicBool>)> {
        let scan = self.scan.as_mut().ok_or(STALE)?;
        let Stage::Ready { plan, .. } = &mut scan.stage else {
            return Err(STALE.into());
        };
        let plan = plan.take_if(|p| p.id == id).ok_or(STALE)?;
        if !confirmed || now >= plan.expires || scan.cancel.load(Ordering::Acquire) {
            return Err(STALE.into());
        }
        // Consume the whole snapshot before dispatch. Even a failed or
        // ambiguous response must not allow reuse of the same evidence.
        scan.stage = Stage::Executing(plan.id);
        Ok((plan.candidate, scan.cancel.clone()))
    }
}

impl Access {
    pub fn set(&self, enabled: bool) -> Result<Option<String>> {
        let mut slot = self.0.lock().map_err(|_| STOP)?;
        *slot = enabled.then(Session::new);
        Ok(slot.as_ref().map(|s| s.grant.clone()))
    }

    fn with<T>(
        &self,
        grant: &str,
        f: impl FnOnce(&mut Session<Snapshot, Candidate>) -> Result<T>,
    ) -> Result<T> {
        let mut slot = self.0.lock().map_err(|_| STOP)?;
        f(slot.as_mut().filter(|s| s.grant == grant).ok_or(STOP)?)
    }

    // The caller holds one foreground reservation through both reads. Only
    // the file worker touches Engine. Never merge Docker rows into its plan.
    pub fn mixed(
        &self,
        grant: &str,
        id: String,
        cancel: Arc<AtomicBool>,
        files: impl FnOnce() -> Result<Value>,
    ) -> Result<Value> {
        self.with(grant, |s| {
            s.begin(id, cancel.clone());
            Ok(())
        })?;
        let (workspace, inventory) = concurrent(files, || {
            docker::scan_snapshot(&|| cancel.load(Ordering::Acquire))
        });
        if cancel.load(Ordering::Acquire) {
            return Err(STOP.into());
        }
        let report = inventory.and_then(|(report, snapshot)| {
            let snapshot = Arc::new(snapshot);
            self.with(grant, |s| {
                s.publish(&cancel, &report, snapshot.engine_key(), snapshot.clone())
            })?;
            Ok(report)
        });
        let mut out = json!({});
        match workspace {
            Ok(value) => out["workspace"] = value,
            Err(error) => out["fileError"] = error.into(),
        }
        match report {
            Ok(value) => out["report"] = value,
            Err(error) => out["dockerError"] = error.into(),
        }
        Ok(out)
    }

    pub fn discard(&self, grant: &str, id: &str) -> Result<()> {
        self.with(grant, |s| {
            if s.scan.as_ref().is_some_and(|scan| scan.id == id) {
                s.scan = None;
            }
            Ok(())
        })
    }

    pub fn keep(&self, grant: &str, id: &str, key: &str, keep: bool) -> Result<()> {
        self.with(grant, |s| s.keep(id, key, keep))
    }

    pub fn preview(&self, grant: &str, id: &str, key: &str) -> Result<Value> {
        self.with(grant, |s| {
            s.prepare(id, key, |snapshot| {
                let candidate = snapshot.preview(key)?;
                if candidate.key != key {
                    return Err(STALE.into());
                }
                let bytes = candidate.bytes;
                Ok((candidate, bytes))
            })
        })
    }

    pub fn cancel(&self, grant: &str, preview: &str) -> Result<()> {
        self.with(grant, |s| s.cancel(preview))
    }
}

fn concurrent<T: Send>(
    files: impl FnOnce() -> Result<Value>,
    inventory: impl FnOnce() -> Result<T> + Send,
) -> (Result<Value>, Result<T>) {
    std::thread::scope(|scope| {
        let reader = scope.spawn(inventory);
        let workspace = files();
        (
            workspace,
            reader
                .join()
                .unwrap_or_else(|_| Err("无法完成 Docker 扫描".into())),
        )
    })
}

// Serialize Docker reads/writes with the existing foreground scan slot.
// Always acquire this lock before Access and never hold it across an await.
pub async fn scan(host: Arc<Host>, id: String, grant: String) -> Result<Value> {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut slot = host.scan.lock().map_err(|_| STOP)?;
        if slot.is_some() {
            return Err(BUSY.into());
        }
        host.docker.with(&grant, |s| {
            s.begin(id.clone(), cancel.clone());
            Ok(())
        })?;
        *slot = Some((id, cancel.clone()));
    }
    let flag = cancel.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        docker::scan_snapshot(&|| flag.load(Ordering::Acquire))
    })
    .await;
    let mut slot = host.scan.lock().map_err(|_| STOP)?;
    slot.take();
    let (report, snapshot) = result.map_err(|_| "无法完成 Docker 扫描")??;
    let snapshot = Arc::new(snapshot);
    host.docker.with(&grant, |s| {
        s.publish(&cancel, &report, snapshot.engine_key(), snapshot.clone())
    })?;
    Ok(report)
}

pub async fn execute(
    host: Arc<Host>,
    grant: String,
    preview: String,
    confirmed: bool,
) -> Result<Value> {
    let (candidate, cancel) = {
        let mut slot = host.scan.lock().map_err(|_| STOP)?;
        if slot.is_some() {
            return Err(BUSY.into());
        }
        let pair = host
            .docker
            .with(&grant, |s| s.confirm(&preview, confirmed, Instant::now()))?;
        *slot = Some((preview, pair.1.clone()));
        pair
    };
    let result = tauri::async_runtime::spawn_blocking(move || {
        docker::execute(candidate, &|| cancel.load(Ordering::Acquire))
    })
    .await;
    let mut slot = host.scan.lock().map_err(|_| STOP)?;
    slot.take();
    // A late revoke cancels preflight but cannot undo an already dispatched
    // operation. Always forward its receipt instead of assuming no change.
    let _ = host.docker.with(&grant, |s| {
        s.scan = None;
        Ok(())
    });
    result.map_err(|_| "Docker 执行结果未知，请重新扫描。".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_reads_start_together_and_do_not_mask_each_other() {
        use std::sync::mpsc::channel;
        let (tx, rx) = channel();
        let (done, wait) = channel();
        let (files, report) = concurrent(
            || {
                rx.recv_timeout(Duration::from_secs(3)).unwrap();
                done.send(()).unwrap();
                Ok(json!("files"))
            },
            move || {
                tx.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(3)).unwrap();
                Err::<Value, _>("offline".into())
            },
        );
        assert_eq!(files.unwrap(), "files");
        assert_eq!(report.unwrap_err(), "offline");
        let (files, report) = concurrent(|| Err("busy".into()), || Ok(7));
        assert!(files.is_err());
        assert_eq!(report.unwrap(), 7);
    }

    type Fake = Session<(), &'static str>;

    fn publish(s: &mut Fake, engine: &str) {
        let flag = Arc::new(AtomicBool::new(false));
        s.begin("scan".into(), flag.clone());
        let report = json!({"groups":[{"rows":[
            {"key":"cache:leaf"}, {"key":"cache:parent"}, {"key":"images:1"}, {"key":"containers:1"}, {"key":"volumes:local:v"}
        ]}]});
        s.publish(&flag, &report, engine, Arc::new(())).unwrap();
    }

    fn preview(s: &mut Fake) -> String {
        let v = s
            .prepare("scan", "cache:leaf", |_| Ok(("native", 12)))
            .unwrap();
        assert_eq!(v["key"], "cache:leaf");
        assert_eq!(v["bytes"], 12);
        assert_eq!(v["ttlSeconds"], 60);
        v["id"].as_str().unwrap().into()
    }

    #[test]
    fn revoked_grant_never_becomes_valid_again() {
        let a = Access::default();
        assert!(a.discard("", "scan").is_err());
        let token = a.set(true).unwrap().unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        a.with(&token, |s| {
            s.begin("scan".into(), flag.clone());
            Ok(())
        })
        .unwrap();
        a.discard(&token, "old").unwrap();
        assert!(!flag.load(Ordering::Acquire));
        a.discard(&token, "scan").unwrap();
        assert!(flag.load(Ordering::Acquire));
        a.set(false).unwrap();
        assert!(a.discard(&token, "scan").is_err());
        a.set(true).unwrap();
        assert!(a.discard(&token, "scan").is_err());
        assert!(Access::default().discard(&token, "scan").is_err());
    }

    #[test]
    fn only_snapshotted_unkept_targets_can_be_previewed() {
        let mut s = Fake::new();
        publish(&mut s, "a");
        for (id, key) in [
            ("old", "cache:leaf"),
            ("scan", "cache:forged"),
            ("scan", "volumes:local:v"),
        ] {
            assert!(s.prepare(id, key, |_| panic!()).is_err());
        }
        assert!(s
            .prepare("scan", "cache:parent", |_| Err("protected".into()))
            .is_err());
        assert!(s.keep("scan", "cache:forged", true).is_err());
        let id = preview(&mut s);
        s.keep("scan", "images:1", true).unwrap();
        assert!(s.kept.contains("images:1"));
        assert!(s.prepare("scan", "images:1", |_| panic!()).is_err());
        assert!(s.confirm(&id, true, Instant::now()).is_err());
        s.keep("scan", "cache:leaf", true).unwrap();
        publish(&mut s, "a");
        assert!(s.prepare("scan", "cache:leaf", |_| panic!()).is_err());
        publish(&mut s, "b");
        preview(&mut s);
    }

    #[test]
    fn manual_targets_obey_keep_rescan_and_one_time_confirmation() {
        for key in ["images:1", "containers:1"] {
            let mut s = Fake::new();
            publish(&mut s, "a");
            let plan = s.prepare("scan", key, |_| Ok(("object", 10))).unwrap();
            s.keep("scan", key, true).unwrap();
            assert!(s
                .confirm(plan["id"].as_str().unwrap(), true, Instant::now())
                .is_err());
            publish(&mut s, "a");
            assert!(s.prepare("scan", key, |_| panic!()).is_err());
            s.keep("scan", key, false).unwrap();
            let plan = s.prepare("scan", key, |_| Ok(("object", 10))).unwrap();
            let id = plan["id"].as_str().unwrap();
            assert_eq!(s.confirm(id, true, Instant::now()).unwrap().0, "object");
            assert!(s.confirm(id, true, Instant::now()).is_err());
        }
    }

    #[test]
    fn preview_is_explicit_short_lived_and_consumed_before_dispatch() {
        let mut s = Fake::new();
        publish(&mut s, "a");
        let id = preview(&mut s);
        assert!(s.confirm(&id, false, Instant::now()).is_err());
        assert!(s.confirm(&id, true, Instant::now()).is_err());
        let id = preview(&mut s);
        assert!(s
            .confirm(&id, true, Instant::now() + Duration::from_secs(60))
            .is_err());
        let id = preview(&mut s);
        s.cancel(&id).unwrap();
        assert!(s.confirm(&id, true, Instant::now()).is_err());
        let old = preview(&mut s);
        let id = preview(&mut s);
        assert!(s.confirm(&old, true, Instant::now()).is_err());
        let (candidate, flag) = s.confirm(&id, true, Instant::now()).unwrap();
        assert_eq!(candidate, "native");
        assert!(s.confirm(&id, true, Instant::now()).is_err());
        assert!(s.prepare("scan", "cache:leaf", |_| panic!()).is_err());
        assert!(!flag.load(Ordering::Acquire));
        s.cancel(&id).unwrap();
        assert!(flag.load(Ordering::Acquire));
    }

    #[test]
    fn superseded_scan_and_cancelled_work_cannot_publish_or_execute() {
        let mut s = Fake::new();
        publish(&mut s, "a");
        let old = preview(&mut s);
        let first = s.scan.as_ref().unwrap().cancel.clone();
        let next = Arc::new(AtomicBool::new(false));
        s.begin("scan".into(), next.clone());
        assert!(first.load(Ordering::Acquire));
        assert!(s.confirm(&old, true, Instant::now()).is_err());
        let report = json!({"groups":[]});
        assert!(s.publish(&first, &report, "a", Arc::new(())).is_err());
        next.store(true, Ordering::Release);
        assert!(s.publish(&next, &report, "a", Arc::new(())).is_err());
        publish(&mut s, "a");
        let id = preview(&mut s);
        let (_, active) = s.confirm(&id, true, Instant::now()).unwrap();
        drop(s);
        assert!(active.load(Ordering::Acquire));
    }

    #[test]
    fn ipc_rejects_extra_arguments_and_missing_confirmation() {
        use super::super::Request;
        for request in [
            json!({"action":"scan_docker","scanId":"a","grant":"g","url":"/images/prune"}),
            json!({"action":"execute_docker","grant":"g","previewId":"p"}),
            json!({"action":"execute_docker","grant":"g","previewId":"p","confirmed":true,"key":"cache:x"}),
            json!({"action":"preview_docker","grant":"g","scanId":"s","key":"cache:x","bytes":1}),
        ] {
            assert!(serde_json::from_value::<Request>(request).is_err());
        }
        assert!(serde_json::from_value::<Request>(
            json!({"action":"execute_docker","grant":"g","previewId":"p","confirmed":true})
        )
        .is_ok());
    }
}
