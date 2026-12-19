//! Custodian's local M1 execution journal. The IPC boundary accepts opaque IDs only.
pub mod automatic;
#[cfg(unix)]
mod checkouts;
mod build_record;
pub use build_record::inspect_build_record;
#[cfg(target_os = "macos")]
pub use project::provenance::cargo_check;
mod gemini;
mod history_actions;
mod project;
#[cfg(target_os = "macos")]
pub use project::tools::{tool_cache_path, gpu::graphics_cache_path, obsolete::{obsolete_extension_path, verify_obsolete_marker}};
#[cfg(target_os = "macos")]
mod resources;
mod session_metadata;
mod watch;
mod workspace;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub type PResult<T> = Result<T, String>;
/// Receives display-only scan progress. It never carries authorization.
pub type Progress<'a> = &'a dyn Fn(Value);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileIdentity {
    pub key: String,
    pub sha256: String,
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecycleResult {
    pub token: String,
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub before_ms: i64,
    pub after_ms: i64,
}
#[derive(Debug, Clone)]
pub struct PurgeResult {
    pub before_bytes: u64,
    pub after_bytes: u64,
    pub before_ms: i64,
    pub after_ms: i64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRef {
    pub id: String,
    pub pid: u32,
    pub started: String,
    pub port: u16,
    pub owner: String,
    pub private: Value,
}
/// Read-only observations have no executable resource ID.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessReading {
    pub pid: u32,
    pub name: String,
    /// Resident pages only. Misses compressed memory and counts shared pages.
    pub rss_bytes: u64,
    /// The OS physical footprint (what Activity Monitor shows). Absent when the system refuses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_bytes: Option<u64>,
    pub files: Vec<String>,
    pub project: Option<String>,
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening_ports: Option<Vec<u16>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_micros: Option<u64>,
}

pub trait Platform: Send + Sync {
    fn recycle_release(
        &self,
        _root: &Path,
        _path: &Path,
        _expected: &FileIdentity,
        _root_key: &str,
        _parent_key: &str,
    ) -> PResult<RecycleResult> {
        Err("该平台未验证发布包回收".into())
    }
    fn restore_release(
        &self,
        _root: &Path,
        _path: &Path,
        _expected: &FileIdentity,
        _token: &str,
    ) -> PResult<()> {
        Err("该平台未验证发布包恢复".into())
    }
    /// Moves one verified build folder or agent worktree to the Trash.
    fn recycle_folder(
        &self,
        _root: &Path,
        _path: &Path,
        _key: &str,
        _root_key: &str,
        _parent_key: &str,
    ) -> PResult<RecycleResult> {
        Err("该平台未验证文件夹回收".into())
    }
    fn restore_folder(&self, _root: &Path, _path: &Path, _key: &str, _token: &str) -> PResult<()> {
        Err("该平台未验证文件夹恢复".into())
    }
    /// Whether this exact file or folder is still at the path. Follows no links.
    fn entry_present(&self, _path: &Path, _key: &str) -> PResult<bool> {
        Err("该平台未验证条目位置".into())
    }
    /// Bytes that deleting this file alone would free, when the volume can tell.
    fn exclusive_bytes(&self, _path: &Path) -> Option<u64> {
        None
    }
    fn session_processes(
        &self,
        _rows: &[Value],
        _scope: &[String],
    ) -> PResult<Vec<ProcessReading>> {
        Err("当前平台缺少真实会话进程采样".into())
    }

    fn file_key(&self, path: &Path) -> PResult<String>;
    fn directory_key(&self, path: &Path) -> PResult<String>;
    fn locate(&self, _root: &Path, _expected: &FileIdentity, _token: &str) -> PResult<()> {
        Err("当前平台不支持定位回收条目".into())
    }
    fn recycle(&self, root: &Path, path: &Path, expected: &FileIdentity) -> PResult<RecycleResult>;
    fn purge(&self, _root: &Path, _path: &Path, _expected: &FileIdentity) -> PResult<PurgeResult> {
        Err("此平台尚未提供永久删除".into())
    }
    fn restore(
        &self,
        root: &Path,
        path: &Path,
        expected: &FileIdentity,
        token: &str,
    ) -> PResult<()>;
    fn start_services(&self, root: &Path) -> PResult<Vec<ServiceRef>>;
    fn inspect_service(&self, root: &Path, service: &ServiceRef) -> PResult<Value>;
    fn stop_service(&self, root: &Path, service: &ServiceRef) -> PResult<Value>;
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn parse<T: serde::de::DeserializeOwned>(s: &str) -> PResult<T> {
    serde_json::from_str(s).map_err(err)
}
pub fn identify(platform: &dyn Platform, path: &Path) -> PResult<FileIdentity> {
    identify_checked(platform, path, &|| Ok(()))
}
fn identify_checked(
    platform: &dyn Platform,
    path: &Path,
    check: &dyn Fn() -> PResult<()>,
) -> PResult<FileIdentity> {
    let meta = fs::symlink_metadata(path).map_err(err)?;
    if !meta.file_type().is_file() {
        return Err("不是普通独占文件".into());
    }
    let key = platform.file_key(path)?;
    let mut reader = fs::File::open(path).map_err(err)?;
    let mut hash = Sha256::new();
    let mut buf = [0; 16384];
    let mut bytes = 0u64;
    loop {
        check()?;
        let n = reader.read(&mut buf).map_err(err)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        hash.update(&buf[..n]);
    }
    if bytes != meta.len() || key != platform.file_key(path)? {
        return Err("读取期间身份变化".into());
    }
    Ok(FileIdentity {
        key,
        bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}

struct Sample {
    id: &'static str,
    source: &'static str,
    name: &'static str,
    relative: &'static str,
    pinned: bool,
}
const SAMPLES: [Sample; 3] = [
    Sample {
        id: "cache-a",
        source: "A",
        name: "来源 A 的独占缓存",
        relative: "A/cache.bin",
        pinned: false,
    },
    Sample {
        id: "cache-b",
        source: "B",
        name: "来源 B 的独占缓存",
        relative: "B/cache.bin",
        pinned: false,
    },
    Sample {
        id: "keep",
        source: "A",
        name: "固定保留文件",
        relative: "A/keep.txt",
        pinned: true,
    },
];
fn sample(item: &str) -> PResult<&'static Sample> {
    SAMPLES
        .iter()
        .find(|s| s.id == item)
        .ok_or_else(|| "未知样例".into())
}
fn check_directory(path: &Path) -> PResult<()> {
    let meta = fs::symlink_metadata(path).map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err("隔离目录被重解析点替换".into());
        }
    }
    if !meta.file_type().is_dir() {
        return Err("隔离目录类型已变化".into());
    }
    Ok(())
}

pub struct Engine {
    #[cfg(target_os="macos")]
    memo:project::Memo,
    project: project::ProjectSelection,
    db: Connection,
    data: PathBuf,
    platform: Arc<dyn Platform>,
}
impl Engine {
    pub fn open(app_data: &Path, platform: Arc<dyn Platform>) -> PResult<Self> {
        fs::create_dir_all(app_data).map_err(err)?;
        let data = fs::canonicalize(app_data).map_err(err)?;
        let db = Connection::open(data.join("custodian.sqlite3")).map_err(err)?;
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(err)?;
        db.execute_batch(include_str!("schema.sql")).map_err(err)?;
        let engine = Self {
            db,
            data,
            platform,
            project: project::ProjectSelection::default(),
            #[cfg(target_os="macos")]
            memo:Default::default(),
        };
        engine.reconcile()?;
        engine.open_projects()?;
        engine.recover_history_actions()?;
        Ok(engine)
    }
    fn setting(&self, key: &str) -> PResult<Option<String>> {
        self.db
            .query_row("SELECT value FROM settings WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err)
    }
    fn root(&self) -> PResult<PathBuf> {
        let name = self.setting("fixture")?.ok_or("请先创建隔离样例")?;
        if Uuid::parse_str(&name).map_err(err)?.to_string() != name {
            return Err("隔离目录登记无效".into());
        }
        let base = self.data.join("fixtures");
        check_directory(&base)?;
        let root = base.join(name);
        self.verify_directory("root", &root)?;
        Ok(root)
    }
    fn verify_directory(&self, name: &str, path: &Path) -> PResult<()> {
        check_directory(path)?;
        let key: String = self
            .db
            .query_row(
                "SELECT identity FROM directories WHERE name=?",
                [name],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?
            .ok_or("缺少创建时的目录身份，不能复核此样例")?;
        if self.platform.directory_key(path)? != key {
            return Err("隔离目录身份已变化".into());
        }
        Ok(())
    }
    fn path(&self, s: &Sample) -> PResult<PathBuf> {
        let root = self.root()?;
        self.verify_directory(s.source, &root.join(s.source))?;
        Ok(root.join(s.relative))
    }
    fn baseline(&self, item: &str) -> PResult<FileIdentity> {
        let data: String = self
            .db
            .query_row(
                "SELECT identity FROM originals WHERE item=?1",
                [item],
                |r| r.get(0),
            )
            .map_err(err)?;
        parse(&data)
    }
    /// Only the first request creates files. Reopening cannot overwrite sample evidence.
    pub fn create_fixture(&mut self) -> PResult<Value> {
        if self.setting("fixture")?.is_some() {
            return self.scan();
        }
        let base = self.data.join("fixtures");
        if !base.exists() {
            fs::create_dir(&base).map_err(err)?;
        }
        check_directory(&base)?;
        let name = id();
        let root = base.join(&name);
        fs::create_dir(&root).map_err(err)?;
        for source in ["A", "B"] {
            fs::create_dir(root.join(source)).map_err(err)?;
        }
        let tx = self.db.transaction().map_err(err)?;
        for (name, path) in [
            ("root", root.clone()),
            ("A", root.join("A")),
            ("B", root.join("B")),
        ] {
            let identity = self.platform.directory_key(&path)?;
            tx.execute(
                "INSERT INTO directories(name,identity) VALUES(?,?)",
                params![name, identity],
            )
            .map_err(err)?;
        }
        for s in &SAMPLES {
            let path = root.join(s.relative);
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&path)
                .map_err(err)?;
            writeln!(file, "Custodian 隔离样例 {} {}", s.id, name).map_err(err)?;
            file.sync_all().map_err(err)?;
            drop(file);
            let identity = identify(self.platform.as_ref(), &path)?;
            tx.execute(
                "INSERT INTO originals(item,identity) VALUES(?,?)",
                params![s.id, json!(identity).to_string()],
            )
            .map_err(err)?;
        }
        tx.execute(
            "INSERT INTO settings(key,value) VALUES('fixture',?)",
            [name],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        self.scan()
    }
    fn source(&self, source: &str) -> PResult<(bool, i64, bool)> {
        self.db
            .query_row(
                "SELECT enabled,generation,review FROM sources WHERE id=?",
                [source],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(err)
    }
    fn observe_file(&self, s: &Sample) -> PResult<Value> {
        let path = self.path(s)?;
        let baseline = self.baseline(s.id)?;
        let read = identify(self.platform.as_ref(), &path);
        let (enabled, _, _) = self.source(s.source)?;
        let matched = read.as_ref().is_ok_and(|i| i == &baseline);
        let evidence = match read {
            Ok(i) => json!({"sha256":i.sha256,"bytes":i.bytes,"key":i.key}),
            Err(e) => json!({"error":e}),
        };
        let mut evidence = evidence;
        evidence["baselineSha256"] = json!(baseline.sha256);
        evidence["baselineKey"] = json!(baseline.key);
        evidence["baselineMatches"] = json!(matched);
        evidence["observedMs"] = json!(now());
        Ok(
            json!({"id":s.id,"kind":if s.pinned {"pinned"} else {"cache"},"source":s.source,"name":s.name,"path":path,
            "present":fs::symlink_metadata(&path).is_ok(),"selectable":enabled&&!s.pinned&&matched,"evidence":evidence}),
        )
    }
    fn files(&self) -> PResult<Vec<Value>> {
        Ok(SAMPLES.iter().map(|s| self.observe_file(s).unwrap_or_else(|e|
            json!({"id":s.id,"kind":if s.pinned {"pinned"} else {"cache"},"source":s.source,"name":s.name,
                "path":s.relative,"selectable":false,"present":false,"evidence":{"error":e,"observedMs":now()}})
        )).collect())
    }
    fn services(&self) -> PResult<Vec<ServiceRef>> {
        let mut stmt = self
            .db
            .prepare("SELECT data FROM services ORDER BY CASE item WHEN 'target' THEN 0 ELSE 1 END")
            .map_err(err)?;
        let data = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        data.iter().map(|s| parse(s)).collect()
    }
    fn observe_service(&self, s: &ServiceRef) -> PResult<Value> {
        let source = if s.id == "target" { "A" } else { "B" };
        let root = self.root()?;
        let mut evidence = self
            .platform
            .inspect_service(&root, s)
            .unwrap_or_else(|e| json!({"error":e,"verified":false}));
        if !evidence.is_object() {
            return Err("服务核验回传格式无效".into());
        }
        evidence["pid"] = json!(s.pid);
        evidence["port"] = json!(s.port);
        evidence["started"] = json!(s.started);
        evidence["owner"] = json!(s.owner);
        let verified = evidence["verified"] == true;
        Ok(
            json!({"id":s.id,"kind":"service","source":source,"name":if s.id=="target" {"目标服务"}else{"对照服务"},"path":root,
            "selectable":s.id=="target"&&self.source(source)?.0&&verified,"present":verified,"evidence":evidence}),
        )
    }
    fn observations(&self) -> PResult<Vec<Value>> {
        let mut items = self.files()?;
        for s in self.services()? {
            items.push(self.observe_service(&s).unwrap_or_else(|e| json!({
                "id":s.id,"kind":"service","source":if s.id=="target"{"A"}else{"B"},
                "name":if s.id=="target"{"目标服务"}else{"对照服务"},"path":"","selectable":false,"present":false,
                "evidence":{"pid":s.pid,"started":s.started,"port":s.port,"owner":s.owner,"verified":false,"error":e}
            })));
        }
        Ok(items)
    }
    pub fn start_services(&mut self) -> PResult<Value> {
        let root = self.root()?;
        if !self.services()?.is_empty() {
            return Err("此组样例已登记服务。请核对原始服务及其回执。".into());
        }
        let services = self.platform.start_services(&root)?;
        if services.len() != 2
            || !["target", "control"]
                .iter()
                .all(|id| services.iter().any(|s| s.id == *id))
        {
            return Err("样例服务登记不完整".into());
        }
        let tx = self.db.transaction().map_err(err)?;
        for s in &services {
            tx.execute(
                "INSERT INTO services(item,data) VALUES(?,?)",
                params![s.id, json!(s).to_string()],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        self.scan()
    }
    pub fn scan(&mut self) -> PResult<Value> {
        let root = self.root()?;
        let start = std::time::Instant::now();
        let manifest = custodian_scan::snapshot(&root).map_err(err)?;
        let resources = self.observations()?;
        self.db.execute("INSERT INTO snapshots(at,observations) VALUES(?,?)",
            params![now(),json!({"fileCount":manifest.count,"bytes":manifest.bytes,"fingerprint":manifest.fingerprint,"elapsedMs":start.elapsed().as_millis() as u64,"resources":resources}).to_string()]).map_err(err)?;
        self.state()
    }
}

#[derive(Debug)]
struct Job {
    id: String,
    batch: String,
    item: String,
    source: String,
    generation: i64,
    expected: String,
    action: String,
    prior: Option<String>,
    token: Option<String>,
    rule: Option<String>,
}
struct Outcome {
    status: String,
    reason: String,
    evidence: Value,
    token: Option<String>,
}
impl Outcome {
    fn plain(status: &str, reason: impl Into<String>, evidence: Value) -> Self {
        Self {
            status: status.into(),
            reason: reason.into(),
            evidence,
            token: None,
        }
    }
}
impl Engine {
    pub fn state(&self) -> PResult<Value> {
        let root = self
            .setting("fixture")?
            .map(|n| self.data.join("fixtures").join(n));
        let mut sources = vec![];
        for id in ["A", "B"] {
            let (enabled, generation, review) = self.source(id)?;
            sources.push(
                json!({"id":id,"enabled":enabled,"reviewRequired":review,"generation":generation}),
            );
        }
        let sql="SELECT r.id,j.batch,b.rule,j.item,j.action,r.status,r.reason,r.at,r.evidence,
            r.token IS NOT NULL AND NOT EXISTS(SELECT 1 FROM jobs j2 LEFT JOIN receipts r2 ON j2.id=r2.id
              WHERE j2.prior=r.id AND (j2.state!='done' OR r2.status='restored'))
            FROM receipts r JOIN jobs j ON r.id=j.id JOIN batches b ON b.id=j.batch ORDER BY r.at DESC,r.rowid DESC";
        let mut stmt = self.db.prepare(sql).map_err(err)?;
        let receipts=stmt.query_map([],|r| {
            let evidence:String=r.get(8)?;
            Ok(json!({"id":r.get::<_,String>(0)?,"previewId":r.get::<_,String>(1)?,"ruleId":r.get::<_,Option<String>>(2)?,
               "resourceId":r.get::<_,String>(3)?,"action":r.get::<_,String>(4)?,"status":r.get::<_,String>(5)?,
               "reason":r.get::<_,String>(6)?,"at":r.get::<_,i64>(7)?,"evidence":serde_json::from_str::<Value>(&evidence).map_err(|e|rusqlite::Error::FromSqlConversionFailure(8,rusqlite::types::Type::Text,Box::new(e)))?,"canRestore":r.get::<_,bool>(9)?}))
        }).map_err(err)?.collect::<Result<Vec<_>,_>>().map_err(err)?;
        let mut stmt=self.db.prepare("SELECT b.id,b.rule,b.due,count(*) FROM jobs j JOIN batches b ON b.id=j.batch WHERE b.rule IS NOT NULL AND j.state IN ('ready','running') GROUP BY b.id ORDER BY b.due").map_err(err)?;
        let queue=stmt.query_map([],|r| Ok(json!({"previewId":r.get::<_,String>(0)?,"ruleId":r.get::<_,String>(1)?,"dueMs":r.get::<_,i64>(2)?,"pending":r.get::<_,i64>(3)?}))).map_err(err)?.collect::<Result<Vec<_>,_>>().map_err(err)?;
        let resources = if root.is_some() {
            self.observations()?
        } else {
            vec![]
        };
        Ok(
            json!({"root":root,"database":self.data.join("custodian.sqlite3"),"background":self.setting("background")?.as_deref()==Some("true"),
            "sources":sources,"resources":resources,"receipts":receipts,"queue":queue}),
        )
    }
    fn plan(
        &mut self,
        ids: Vec<String>,
        method: &str,
        rule: Option<&str>,
        due: Option<i64>,
    ) -> PResult<Value> {
        if !matches!(method, "recycle" | "purge") || (rule.is_some() && method != "recycle") {
            return Err("文件方式无效".into());
        }
        if ids.is_empty() {
            return Err("请选择资源".into());
        }
        let rows = self.observations()?;
        let mut jobs = vec![];
        let mut items = vec![];
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id.clone()) {
                return Err("重复选择".into());
            }
            let row = rows.iter().find(|r| r["id"] == id).ok_or("资源 ID 无效")?;
            if row["selectable"] != true {
                return Err(format!("{id} 当前不能处理"));
            }
            let source = row["source"].as_str().ok_or("来源缺失")?.to_owned();
            let (_, generation, review) = self.source(&source)?;
            if rule.is_some() && review {
                return Err(format!("来源 {source} 的规则待复核"));
            }
            let (expected, action) = if row["kind"] == "service" {
                let service = self
                    .services()?
                    .into_iter()
                    .find(|s| s.id == id)
                    .ok_or("服务未登记")?;
                (json!(service), "stop")
            } else {
                let s = sample(&id)?;
                (json!(self.baseline(s.id)?), method)
            };
            jobs.push((id, source, generation, expected, action));
            let mut item = row.clone();
            item["action"] = json!(action);
            items.push(item);
        }
        let tx = self.db.transaction().map_err(err)?;
        if rule.is_none() {
            // Permanent deletion belongs to the last reviewed manual selection only.
            tx.execute(
                "UPDATE jobs SET state='superseded' WHERE state='ready' AND batch IN
                (SELECT batch FROM jobs WHERE action='purge' AND state='ready')",
                [],
            )
            .map_err(err)?;
        }
        let batch = id();
        tx.execute(
            "INSERT INTO batches(id,rule,due) VALUES(?,?,?)",
            params![batch, rule, due],
        )
        .map_err(err)?;
        for (item, source, generation, expected, action) in jobs {
            tx.execute("INSERT INTO jobs(id,batch,item,source,generation,expected,action,state) VALUES(?,?,?,?,?,?,?,'ready')",
                params![id(),batch,item,source,generation,expected.to_string(),action]).map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(json!({"id":batch,"method":method,"items":items}))
    }
    pub fn preview(&mut self, ids: Vec<String>) -> PResult<Value> {
        self.preview_with_method(ids, "recycle")
    }
    pub fn preview_with_method(&mut self, ids: Vec<String>, method: &str) -> PResult<Value> {
        self.plan(ids, method, None, None)
    }
    pub fn set_source(&mut self, source: &str, enabled: bool) -> PResult<Value> {
        self.source(source)?;
        self.db.execute("UPDATE sources SET enabled=?1,generation=generation+1,review=1 WHERE id=?2 AND enabled!=?1",params![enabled,source]).map_err(err)?;
        self.state()
    }
    pub fn review_source(&mut self, source: &str) -> PResult<Value> {
        let (enabled, _, _) = self.source(source)?;
        if !enabled {
            return Err("请先启用来源".into());
        }
        let s = SAMPLES
            .iter()
            .find(|s| s.source == source && !s.pinned)
            .ok_or("未知来源")?;
        if self.observe_file(s)?["selectable"] != true {
            return Err("当前缓存或归属无法复核".into());
        }
        self.db
            .execute("UPDATE sources SET review=0 WHERE id=?", [source])
            .map_err(err)?;
        self.state()
    }
    pub fn set_background(&mut self, enabled: bool) -> PResult<Value> {
        self.db.execute("INSERT INTO settings(key,value) VALUES('background',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[enabled.to_string()]).map_err(err)?;
        self.state()
    }
    pub fn queue_rule(&mut self, delay_seconds: u64) -> PResult<Value> {
        if self.setting("background")?.as_deref() != Some("true") {
            return Err("请先启用后台运行".into());
        }
        if delay_seconds > 86_400 {
            return Err("样例延时上限为 24 小时".into());
        }
        let active:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM jobs j JOIN batches b ON b.id=j.batch WHERE b.rule IS NOT NULL AND j.state!='done')",[],|r|r.get(0)).map_err(err)?;
        if active {
            return Err("已有一轮缓存规则排队".into());
        }
        let mut eligible = Vec::new();
        for s in SAMPLES.iter().filter(|s| !s.pinned) {
            let (enabled, _, review) = self.source(s.source)?;
            if enabled && !review && self.observe_file(s).is_ok_and(|r| r["selectable"] == true) {
                eligible.push(s.id.to_owned());
            }
        }
        self.plan(
            eligible,
            "recycle",
            Some("m1-cache"),
            Some(now() + delay_seconds as i64 * 1000),
        )?;
        self.state()
    }
    fn ready_ids(&self, batch: &str) -> PResult<Vec<String>> {
        let mut stmt = self
            .db
            .prepare("SELECT id FROM jobs WHERE batch=? AND state='ready' ORDER BY rowid")
            .map_err(err)?;
        let ids = stmt
            .query_map([batch], |r| r.get(0))
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        Ok(ids)
    }
    fn execute_batch(&mut self, batch: &str) -> PResult<()> {
        for job in self.ready_ids(batch)? {
            self.execute_one(&job)?;
        }
        Ok(())
    }
    pub fn execute(&mut self, preview_id: &str) -> PResult<Value> {
        let superseded: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM jobs WHERE batch=? AND state='superseded')",
                [preview_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        if superseded {
            return Err("永久删除预览已失效，请重新核对本次选择".into());
        }
        let manual: bool = self
            .db
            .query_row(
                "SELECT rule IS NULL FROM batches WHERE id=?",
                [preview_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        if !manual {
            return Err("规则批次由调度器执行".into());
        }
        self.execute_batch(preview_id)?;
        self.state()
    }
    pub fn run_due(&mut self) -> PResult<Value> {
        // The idle scheduler never starts a scan and never inspects a live service.
        let mut count = 0;
        if self.setting("background")?.as_deref() == Some("true") {
            let mut stmt=self.db.prepare("SELECT DISTINCT b.id FROM batches b JOIN jobs j ON j.batch=b.id WHERE b.rule IS NOT NULL AND b.due<=? AND j.state='ready' ORDER BY b.due").map_err(err)?;
            let batches = stmt
                .query_map([now()], |r| r.get::<_, String>(0))
                .map_err(err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(err)?;
            drop(stmt);
            for batch in batches {
                self.execute_batch(&batch)?;
                count += 1;
            }
        }
        Ok(json!({"batchesExecuted":count}))
    }
    fn load_job(&self, id: &str) -> PResult<Job> {
        self.db.query_row("SELECT j.id,j.batch,j.item,j.source,j.generation,j.expected,j.action,j.prior,j.token,b.rule FROM jobs j JOIN batches b ON b.id=j.batch WHERE j.id=?",[id],|r| Ok(Job{id:r.get(0)?,batch:r.get(1)?,item:r.get(2)?,source:r.get(3)?,generation:r.get(4)?,expected:r.get(5)?,action:r.get(6)?,prior:r.get(7)?,token:r.get(8)?,rule:r.get(9)?})).map_err(err)
    }
    fn recycled_item(&self, receipt_id: &str) -> PResult<(Job, String)> {
        let job = self.load_job(receipt_id)?;
        if job.action != "recycle" {
            return Err("需要回收动作回执".into());
        }
        let token: String = self
            .db
            .query_row(
                "SELECT token FROM receipts WHERE id=? AND status='recycled'",
                [receipt_id],
                |r| r.get(0),
            )
            .map_err(err)?;
        // A user may retry a failed or interrupted restore. Its destination must
        // still be vacant and the adapter must rebind the exact original entry.
        let already:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM jobs j LEFT JOIN receipts r ON r.id=j.id WHERE j.prior=? AND (j.state!='done' OR r.status='restored'))",[receipt_id],|r|r.get(0)).map_err(err)?;
        if already {
            return Err("该条目已恢复或正在处理".into());
        }
        Ok((job, token))
    }
    pub fn locate(&self, receipt_id: &str) -> PResult<Value> {
        let (job, token) = self.recycled_item(receipt_id)?;
        let s = sample(&job.item)?;
        let expected: FileIdentity = parse(&job.expected)?;
        if s.pinned || s.source != job.source || self.baseline(s.id)? != expected {
            return Err("回收回执与原始样例不符".into());
        }
        self.platform.locate(&self.root()?, &expected, &token)?;
        Ok(Value::Null)
    }
    pub fn restore(&mut self, receipt_id: &str) -> PResult<Value> {
        let (job, token) = self.recycled_item(receipt_id)?;
        let tx = self.db.transaction().map_err(err)?;
        let new_id = id();
        let batch = id();
        tx.execute("INSERT INTO batches(id) VALUES(?)", [&batch])
            .map_err(err)?;
        tx.execute("INSERT INTO jobs(id,batch,item,source,generation,expected,action,state,prior,token) VALUES(?,?,?,?,?,?,'restore','ready',?,?)",
            params![new_id,batch,job.item,job.source,job.generation,job.expected,receipt_id,token]).map_err(err)?;
        tx.commit().map_err(err)?;
        self.execute_one(&new_id)?;
        self.state()
    }
}

impl Engine {
    fn execute_one(&mut self, job_id: &str) -> PResult<()> {
        let job = self.load_job(job_id)?;
        let before = self.safely_observe();
        let claimed = self
            .db
            .execute(
                "UPDATE jobs SET state='running',before_state=? WHERE id=? AND state='ready'",
                params![before.to_string(), job_id],
            )
            .map_err(err)?;
        if claimed == 0 {
            return Ok(());
        }
        // A committed intent is never blindly reissued after process failure.
        let outcome = self
            .perform(&job)
            .unwrap_or_else(|e| Outcome::plain("unknown", e, json!({})));
        self.finish(&job, before, outcome)
    }
    fn safely_observe(&self) -> Value {
        match self.observations() {
            Ok(v) => json!(v),
            Err(e) => json!({"error":e,"observedMs":now()}),
        }
    }
    fn finish(&mut self, j: &Job, before: Value, outcome: Outcome) -> PResult<()> {
        let after = self.safely_observe();
        let mut checks = vec![];
        for s in &SAMPLES {
            let selected: bool = self
                .db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE batch=? AND item=?)",
                    params![j.batch, s.id],
                    |r| r.get(0),
                )
                .map_err(err)?;
            if selected {
                continue;
            }
            let find = |rows: &Value| {
                rows.as_array()?
                    .iter()
                    .find(|r| r["id"] == s.id)?
                    .get("evidence")?
                    .get("sha256")?
                    .as_str()
                    .map(str::to_owned)
            };
            let previous = find(&before);
            let current = find(&after);
            let unchanged = previous.as_ref().zip(current.as_ref()).map(|(a, b)| a == b);
            checks.push(json!({"resourceId":s.id,"beforeSha256":previous,"afterSha256":current,"unchanged":unchanged}));
        }
        let evidence = json!({"operation":outcome.evidence,"before":before,"after":after,"unselectedFileChecks":checks,"previewId":j.batch,"priorReceiptId":j.prior});
        let tx = self.db.transaction().map_err(err)?;
        tx.execute(
            "INSERT INTO receipts(id,status,reason,at,evidence,token) VALUES(?,?,?,?,?,?)",
            params![
                j.id,
                outcome.status,
                outcome.reason,
                now(),
                evidence.to_string(),
                outcome.token
            ],
        )
        .map_err(err)?;
        tx.execute(
            "UPDATE jobs SET state='done',token=NULL WHERE id=?",
            [&j.id],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
        Ok(())
    }
    fn perform(&self, j: &Job) -> PResult<Outcome> {
        if j.action != "restore" {
            let (enabled, generation, review) = self.source(&j.source)?;
            if !enabled {
                return Ok(Outcome::plain(
                    "skipped",
                    "来源已停用",
                    json!({"source":j.source}),
                ));
            }
            if generation != j.generation || (review && j.rule.is_some()) {
                return Ok(Outcome::plain(
                    "skipped",
                    "来源授权已变化，需要重新复核",
                    json!({"expectedGeneration":j.generation,"actualGeneration":generation}),
                ));
            }
        }
        let root = match self.root() {
            Ok(root) => root,
            Err(e) => {
                return Ok(Outcome::plain(
                    "skipped",
                    "隔离根无法复核",
                    json!({"error":e}),
                ))
            }
        };
        if j.action == "stop" {
            let s: ServiceRef = parse(&j.expected)?;
            if j.item != "target" || s.id != "target" {
                return Ok(Outcome::plain("skipped", "对照服务保留", json!({})));
            }
            let check = self
                .platform
                .inspect_service(&root, &s)
                .unwrap_or_else(|e| json!({"verified":false,"error":e}));
            if check["verified"] != true {
                return Ok(Outcome::plain("skipped", "服务身份或归属无法复核", check));
            }
            let observation = self.platform.stop_service(&root, &s)?;
            let status = observation["status"]
                .as_str()
                .unwrap_or("unverifiable")
                .to_owned();
            let reason = match status.as_str() {
                "stopped" => "原进程已退出",
                "still_running" => "原进程仍在运行",
                "restarted" => "服务已重新启动",
                "port_taken" => "端口被其他进程接管",
                _ => "无法核验服务状态",
            };
            return Ok(Outcome::plain(&status, reason, observation));
        }
        let s = sample(&j.item)?;
        if s.pinned || s.source != j.source {
            return Ok(Outcome::plain("skipped", "固定保留或归属不符", json!({})));
        }
        let path = match self.path(s) {
            Ok(path) => path,
            Err(e) => {
                return Ok(Outcome::plain(
                    "skipped",
                    "隔离样例目录身份已变化",
                    json!({"error":e}),
                ))
            }
        };
        let expected: FileIdentity = parse(&j.expected)?;
        if self.baseline(s.id)? != expected {
            return Ok(Outcome::plain("skipped", "原始登记身份已变化", json!({})));
        }
        match j.action.as_str() {
            "restore" => {
                match fs::symlink_metadata(&path) {
                    Ok(_) => {
                        return Ok(Outcome::plain(
                            "skipped",
                            "原路径已被占用",
                            json!({"originalPath":path}),
                        ))
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    Err(e) => return Err(err(e)),
                }
                self.platform.restore(
                    &root,
                    &path,
                    &expected,
                    j.token.as_deref().ok_or("缺少回收条目标识")?,
                )?;
                let restored = identify(self.platform.as_ref(), &path)?;
                let matches =
                    restored.sha256 == expected.sha256 && restored.bytes == expected.bytes;
                Ok(Outcome::plain(
                    if matches { "restored" } else { "unknown" },
                    if matches {
                        "已恢复到原路径，内容哈希一致"
                    } else {
                        "原路径内容与初态不一致"
                    },
                    json!({"originalPath":path,"expected":expected,"restored":restored,"hashMatches":matches}),
                ))
            }
            "recycle" | "purge" => {
                let identity = match identify(self.platform.as_ref(), &path) {
                    Ok(i) => i,
                    Err(e) => {
                        return Ok(Outcome::plain(
                            "skipped",
                            "无法复核原文件身份",
                            json!({"error":e}),
                        ))
                    }
                };
                if identity != expected {
                    return Ok(Outcome::plain(
                        "skipped",
                        "文件身份或内容已变化",
                        json!({"expected":expected,"observed":identity}),
                    ));
                }
                if j.action == "purge" {
                    if j.rule.is_some() {
                        return Ok(Outcome::plain("skipped", "此规则仅授权回收", json!({})));
                    }
                    let result = self.platform.purge(&root, &path, &expected)?;
                    let absent = matches!(fs::symlink_metadata(&path),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
                    let evidence = json!({"originalPath":path,"identity":identity,"originalPathAbsent":absent,
                        "sameVolumeFreeBytesBefore":result.before_bytes,"sameVolumeFreeBytesAfter":result.after_bytes,
                        "sampleBeforeMs":result.before_ms,"sampleAfterMs":result.after_ms,
                        "observedNetBytes":result.after_bytes as i128-result.before_bytes as i128,
                        "attributableReleasedBytes":Value::Null});
                    return Ok(if absent {
                        Outcome::plain("purged", "已永久删除，原路径已复核", evidence)
                    } else {
                        Outcome::plain("unknown", "系统已处理，原路径状态待核验", evidence)
                    });
                }
                let result = self.platform.recycle(&root, &path, &expected)?;
                let locator = parse::<Value>(&result.token)
                    .ok()
                    .and_then(|t| t.get("location")?.as_str().map(str::to_owned));
                let evidence = json!({"originalPath":path,"identity":identity,"recycleLocator":locator,
                    "sameVolumeFreeBytesBefore":result.before_bytes,"sameVolumeFreeBytesAfter":result.after_bytes,
                    "sampleBeforeMs":result.before_ms,"sampleAfterMs":result.after_ms,
                    "observedNetBytes":result.after_bytes as i128-result.before_bytes as i128,
                    "attributableReleasedBytes":Value::Null});
                let absent = matches!(fs::symlink_metadata(&path),Err(e) if e.kind()==std::io::ErrorKind::NotFound);
                if !absent || result.token.is_empty() {
                    return Ok(Outcome::plain(
                        "unknown",
                        "请复核原路径及回收站条目",
                        evidence,
                    ));
                }
                Ok(Outcome {
                    status: "recycled".into(),
                    reason: "已移入系统回收站".into(),
                    evidence,
                    token: Some(result.token),
                })
            }
            _ => Err("动作无效".into()),
        }
    }
    fn reconcile(&self) -> PResult<()> {
        self.db
            .execute(
                "UPDATE jobs SET state='superseded' WHERE state='ready' AND batch IN
            (SELECT batch FROM jobs WHERE action='purge')",
                [],
            )
            .map_err(err)?;
        // On startup a prior runtime can have died between the shell operation and SQLite commit.
        // Preserve its intent and observations. Neither absence nor presence alone proves disposal.
        let mut stmt=self.db.prepare("SELECT id,before_state,state FROM jobs WHERE state='running' OR (state='ready' AND action='restore')").map_err(err)?;
        let pending = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(err)?;
        for (id, before, state) in pending {
            let evidence = json!({"before":before.as_deref().and_then(|s|parse::<Value>(s).ok()),"after":self.safely_observe(),"reconciledAt":now()});
            let (status, reason) = if state == "ready" {
                ("failed", "恢复请求在系统调用前中断")
            } else {
                ("unknown", "上次操作中断，已复核现场；操作结果待核验")
            };
            let tx = self.db.unchecked_transaction().map_err(err)?;
            tx.execute(
                "INSERT INTO receipts(id,status,reason,at,evidence) VALUES(?,?,?,?,?)",
                params![id, status, reason, now(), evidence.to_string()],
            )
            .map_err(err)?;
            tx.execute("UPDATE jobs SET state='done',token=NULL WHERE id=?", [&id])
                .map_err(err)?;
            tx.commit().map_err(err)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
