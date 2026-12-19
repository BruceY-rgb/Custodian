// Only the standard per-user Desktop endpoint is supported. No CLI, context
// switching, credential helper, fallback socket or user-supplied pathname.
use super::Result;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::{Metadata, OpenOptions};
use std::io::Read;
use std::os::unix::{
    fs::{FileTypeExt, MetadataExt, OpenOptionsExt},
    io::AsRawFd,
    net::UnixStream,
};
use std::path::{Path, PathBuf};

extern "C" {
    fn custodian_docker_disk(path: *const libc::c_char) -> libc::c_int;
    fn custodian_docker_peer(fd: libc::c_int) -> libc::c_int;
}

const CONTEXT: &str = "desktop-linux";
const UNSAFE: &str = "无法核实 Docker 配置或路径。请检查当前用户的 Docker Desktop 设置。";
const REMOTE: &str = "仅支持本机 Docker Desktop。请检查 desktop-linux 上下文和环境变量后重新扫描。";
const OFFLINE: &str = "无法连接 Docker Desktop。请确认它已在本机运行后重新扫描。";
const CHANGED: &str = "Docker 连接或配置发生变化，请重新扫描。";

#[derive(Clone, PartialEq)]
struct Identity(u64, u64, i64, i64);
fn identity(m: &Metadata) -> Identity {
    Identity(m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
}
fn owned(m: &Metadata) -> bool {
    m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o022 == 0
}
fn checked(home: &Path, relative: &str) -> Result<PathBuf> {
    let mut path = home.to_owned();
    for part in relative.split('/') {
        let m = path.symlink_metadata().map_err(|_| UNSAFE)?;
        if !owned(&m) || !m.is_dir() {
            return Err(UNSAFE.into());
        }
        path.push(part);
    }
    Ok(path)
}
fn config(home: &Path, relative: &str) -> Result<(Identity, Value)> {
    const LIMIT: u64 = 1024 * 1024;
    let path = checked(home, relative)?;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| UNSAFE)?;
    let m = file.metadata().map_err(|_| UNSAFE)?;
    if !owned(&m) || !m.is_file() || m.nlink() != 1 || m.len() > LIMIT {
        return Err(UNSAFE.into());
    }
    let mut data = Vec::new();
    (&file)
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| UNSAFE)?;
    if data.len() as u64 != m.len()
        || identity(&m) != identity(&file.metadata().map_err(|_| UNSAFE)?)
    {
        return Err(CHANGED.into());
    }
    let obj = super::strict::decode(&data).map_err(|_| UNSAFE)?;
    // Go also accepts differently cased spellings of tagged struct fields.
    // An alias must never override the context or host we just checked.
    for (map, key) in [
        (&obj, "currentContext"),
        (&obj, "Name"),
        (&obj, "Endpoints"),
        (&obj["Endpoints"], "docker"),
        (&obj["Endpoints"]["docker"], "Host"),
    ] {
        if map
            .as_object()
            .is_some_and(|m| m.keys().any(|k| k != key && k.eq_ignore_ascii_case(key)))
        {
            return Err(REMOTE.into());
        }
    }
    Ok((identity(&m), obj))
}
#[derive(Clone, PartialEq)]
pub(super) struct Endpoint {
    home: PathBuf,
    socket: PathBuf,
    files: [Identity; 3],
}

fn default_env(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> bool {
    [
        "DOCKER_HOST",
        "DOCKER_CONFIG",
        "DOCKER_TLS_VERIFY",
        "DOCKER_TLS",
        "DOCKER_CERT_PATH",
        "DOCKER_API_VERSION",
    ]
    .iter()
    .all(|key| get(key).is_none_or(|v| v.is_empty()))
        && get("DOCKER_CONTEXT").is_none_or(|v| v.is_empty() || v == CONTEXT)
}
impl Endpoint {
    pub(super) fn current() -> Result<Self> {
        if !default_env(|key| std::env::var_os(key)) {
            return Err(REMOTE.into());
        }
        Self::read(std::env::home_dir().ok_or(UNSAFE)?)
    }
    fn read(home: PathBuf) -> Result<Self> {
        if !home.is_absolute() || home.canonicalize().ok().as_ref() != Some(&home) {
            return Err(UNSAFE.into());
        }
        let (cfg, settings) = config(&home, ".docker/config.json")?;
        if settings["currentContext"] != CONTEXT {
            return Err(REMOTE.into());
        }
        let key = Sha256::digest(CONTEXT);
        let (ctx, meta) = config(&home, &format!(".docker/contexts/meta/{key:x}/meta.json"))?;
        let socket = checked(&home, ".docker/run/docker.sock").map_err(|_| OFFLINE)?;
        if meta["Name"] != CONTEXT
            || meta["Endpoints"]["docker"]["Host"]
                != format!("unix://{}", socket.to_str().ok_or(UNSAFE)?)
        {
            return Err(REMOTE.into());
        }
        let m = socket.symlink_metadata().map_err(|_| OFFLINE)?;
        if !owned(&m) || !m.file_type().is_socket() {
            return Err(UNSAFE.into());
        }
        Ok(Self {
            home,
            socket,
            files: [cfg, ctx, identity(&m)],
        })
    }
    pub(super) fn verify(&self) -> Result<()> {
        if !default_env(|k| std::env::var_os(k)) || Self::read(self.home.clone())? != *self {
            return Err(CHANGED.into());
        }
        Ok(())
    }
    pub(super) fn connect(&self) -> Result<UnixStream> {
        self.verify()?;
        let stream = UnixStream::connect(&self.socket).map_err(|_| OFFLINE)?;
        // Authenticate this connected fd, not a PID discovered before connect.
        if unsafe { custodian_docker_peer(stream.as_raw_fd()) } != 1 {
            return Err("无法验证本机 Docker Desktop 后端的身份，已停止扫描。".into());
        }
        self.verify()?;
        Ok(stream)
    }
    pub(super) fn disk_bytes(&self) -> Option<u64> {
        let path = checked(
            &self.home,
            "Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw",
        )
        .ok()?;
        let m = path.symlink_metadata().ok()?;
        if !owned(&m) || !m.is_file() || m.nlink() != 1 {
            return None;
        }
        let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        if unsafe { custodian_docker_disk(name.as_ptr()) } != 1 {
            return None;
        }
        let after = path.symlink_metadata().ok()?;
        if (m.dev(), m.ino()) == (after.dev(), after.ino()) {
            after.blocks().checked_mul(512)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::net::UnixListener;
    #[test]
    fn reject_overrides_replacement_and_proxy_before_get() {
        for key in ["DOCKER_CONTEXT", "DOCKER_HOST", "DOCKER_CONFIG"] {
            assert!(!default_env(|k| (k == key).then(|| "tcp://remote".into())));
        }
        let home = Path::new("/private/tmp").join(format!(
            "docker-test-{}-{}",
            std::process::id(),
            super::super::now()
        ));
        let ctx = home.join(format!(
            ".docker/contexts/meta/{:x}",
            Sha256::digest(CONTEXT)
        ));
        let sock = home.join(".docker/run/docker.sock");
        fs::create_dir(&home).unwrap();
        fs::create_dir_all(&ctx).unwrap();
        fs::create_dir_all(sock.parent().unwrap()).unwrap();
        fs::write(
            home.join(".docker/config.json"),
            r#"{"currentContext":"desktop-linux","CurrentContext":"remote"}"#,
        )
        .unwrap();
        assert!(config(&home, ".docker/config.json").is_err());
        fs::write(
            home.join(".docker/config.json"),
            r#"{"currentContext":"desktop-linux"}"#,
        )
        .unwrap();
        let write_endpoint = |host: String| {
            fs::write(
                ctx.join("meta.json"),
                serde_json::json!({"Name":CONTEXT,"Endpoints":{"docker":{"Host":host}}})
                    .to_string(),
            )
            .unwrap()
        };
        write_endpoint("ssh://remote".into());
        assert!(matches!(Endpoint::read(home.clone()),Err(e) if e==REMOTE));
        write_endpoint(format!("unix://{}", sock.display()));
        assert!(Endpoint::read(home.clone()).is_err());
        let _original = UnixListener::bind(&sock).unwrap();
        let ep = Endpoint::read(home.clone()).unwrap();
        fs::remove_file(&sock).unwrap();
        let proxy = UnixListener::bind(&sock).unwrap();
        let disk = home.join("Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw");
        fs::create_dir_all(disk.parent().unwrap()).unwrap();
        fs::write(disk, "stale").unwrap();
        assert!(ep.disk_bytes().is_none());
        assert!(ep.connect().is_err());
        proxy.set_nonblocking(true).unwrap();
        assert!(proxy.accept().is_err());
        let new = Endpoint::read(home.clone()).unwrap();
        assert!(new.connect().is_err());
        let (mut client, _) = proxy.accept().unwrap();
        assert_eq!(client.read(&mut [0]).unwrap(), 0);
        fs::remove_dir_all(home).unwrap();
    }
}
