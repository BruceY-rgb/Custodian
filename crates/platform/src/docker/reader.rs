// A scan may recover an idempotent Engine GET on a new, authenticated
// connection. This reader never handles BuildKit submissions.
use super::{
    engine_key,
    http::{self, Failure, Query},
    Result,
};
use serde_json::Value;
use std::os::unix::net::UnixStream;

pub(super) struct Reader<'a> {
    pub socket: Option<UnixStream>,
    pub connect: &'a dyn Fn() -> Result<UnixStream>,
    pub key: &'a str,
    pub minor: u32,
    pub stop: &'a dyn Fn() -> bool,
    pub notices: Vec<String>,
    pub retries_left: u8,
}
const STOP: &str = "Docker 扫描超时或已取消，请重新扫描。";

impl Reader<'_> {
    fn stream(&mut self) -> Result<&mut UnixStream> {
        if (self.stop)() {
            return Err(STOP.into());
        }
        if self.socket.is_none() {
            let mut next = (self.connect)()?;
            let info = http::get(&mut next, self.minor, Query::Info, self.stop)?;
            if engine_key(&info)? != self.key {
                return Err("Docker 引擎已变化，请重新扫描。".into());
            }
            self.socket = Some(next);
        }
        Ok(self.socket.as_mut().unwrap())
    }
    pub fn get(&mut self, q: Query<'_>) -> Result<Value> {
        let name = match q {
            Query::Usage => "空间清单",
            Query::Containers => "容器引用",
            Query::Image(_) => "镜像详情",
            Query::Consumers(_) => "镜像引用",
            Query::Container(_) => "容器退出时间",
            Query::Dangling => "悬空镜像",
            Query::Info => "引擎身份",
            Query::Version => "API 版本",
        };
        let (minor, stop) = (self.minor, self.stop);
        let mut retry = None;
        loop {
            let result = http::attempt(self.stream()?, minor, q, stop);
            if stop() {
                return Err(STOP.into());
            }
            let failure = match result {
                Ok(data) if accepts(q, minor, &data) => {
                    if let Some(reason) = retry {
                        self.notices.push(format!(
                            "{name}首次读取失败（{reason}），已重新连接并核实。"
                        ));
                    }
                    return Ok(data);
                }
                Ok(_) => Failure::Invalid,
                Err(e) => e,
            };
            self.socket = None;
            if failure.transient() && retry.is_none() && self.retries_left > 0 {
                self.retries_left -= 1;
                retry = Some(failure.reason());
                continue;
            }
            let message = format!(
                "{name}读取失败（{}）。请检查 Docker Desktop 后重新扫描。",
                failure.reason()
            );
            if matches!(q, Query::Usage | Query::Info | Query::Version) {
                return Err(message);
            }
            if !self.notices.contains(&message) {
                self.notices.push(message)
            }
            // Only dependent categories lose evidence. Never count an
            // unavailable reference list as an empty one.
            return Ok(Value::Null);
        }
    }
}

fn accepts(query: Query<'_>, minor: u32, data: &Value) -> bool {
    match query {
        Query::Usage if minor == 51 => ["Images", "Containers", "Volumes", "BuildCache"]
            .iter()
            .any(|k| data[*k].is_array()),
        Query::Usage => [
            "ImageUsage",
            "ContainerUsage",
            "VolumeUsage",
            "BuildCacheUsage",
        ]
        .iter()
        .any(|k| data[*k].is_object()),
        Query::Containers | Query::Dangling | Query::Consumers(_) => data.is_array(),
        _ => data.is_object(),
    }
}

#[cfg(test)]
mod tests;
