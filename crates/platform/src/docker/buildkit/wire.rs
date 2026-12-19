// Minimal subset of moby/buildkit v0.34 api/services/control/control.proto.
// No socket selection, arbitrary method names or user-supplied filters.
use super::super::Result;
use h2::client::SendRequest;
use prost::Message;
use std::os::unix::net::UnixStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Message)]
pub(super) struct Usage {
    #[prost(message, repeated, tag = "1")]
    pub records: Vec<Row>,
}
#[derive(Message)]
pub(super) struct Row {
    #[prost(string, tag = "1")]
    pub id: String,
    #[prost(bool, tag = "2")]
    pub mutable: bool,
    #[prost(bool, tag = "3")]
    pub in_use: bool,
    #[prost(int64, tag = "4")]
    pub size: i64,
    #[prost(string, tag = "5")]
    pub parent: String,
    #[prost(message, optional, tag = "6")]
    pub created: Option<Stamp>,
    #[prost(message, optional, tag = "7")]
    pub last: Option<Stamp>,
    #[prost(int64, tag = "8")]
    pub uses: i64,
    #[prost(string, tag = "10")]
    pub kind: String,
    #[prost(bool, tag = "11")]
    pub shared: bool,
    #[prost(string, repeated, tag = "12")]
    pub parents: Vec<String>,
}
#[derive(Message)]
pub(super) struct Stamp {
    #[prost(int64, tag = "1")]
    seconds: i64,
    #[prost(int32, tag = "2")]
    nanos: i32,
}
impl Stamp {
    pub fn ns(self) -> Result<i64> {
        if !(0..1_000_000_000).contains(&self.nanos) {
            return Err(BAD.into());
        }
        self.seconds
            .checked_mul(1_000_000_000)
            .and_then(|s| s.checked_add(self.nanos.into()))
            .ok_or(BAD.into())
    }
}
#[derive(Message)]
pub(super) struct Info {
    #[prost(message, optional, tag = "1")]
    pub buildkit: Option<Version>,
}
#[derive(Message)]
pub(super) struct Version {
    #[prost(string, tag = "2")]
    pub version: String,
}
#[derive(Message)]
pub(super) struct Query {
    #[prost(string, repeated, tag = "1")]
    pub filter: Vec<String>,
}
#[derive(Message)]
pub(super) struct Single {
    #[prost(string, required, tag = "1")]
    pub filter: String,
    // No all, reservedSpace, maxUsedSpace or minFreeSpace fields.
    #[prost(int64, required, tag = "3")]
    pub keep_ns: i64,
}
pub(super) const BAD: &str = "BuildKit 响应未能核实";
const MAX: usize = 32 * 1024 * 1024;
pub(super) type Client = SendRequest<bytes::Bytes>;
pub(super) async fn open(stream: UnixStream, minor: u32) -> Result<Client> {
    let mut io = tokio::net::UnixStream::from_std(stream).map_err(|_| BAD)?;
    let upgrade=format!("POST /v1.{minor}/grpc HTTP/1.1\r\nHost: localhost\r\nConnection: Upgrade\r\nUpgrade: h2c\r\nContent-Length: 0\r\n\r\n");
    io.write_all(upgrade.as_bytes()).await.map_err(|_| BAD)?;
    let mut buf = Vec::new();
    while !buf.ends_with(b"\r\n\r\n") {
        if buf.len() >= 8192 {
            return Err(BAD.into());
        }
        buf.push(io.read_u8().await.map_err(|_| BAD)?);
    }
    if !buf.starts_with(b"HTTP/1.1 101 ") {
        return Err("Docker 未提供 BuildKit 连接".into());
    }
    let (client, conn) = h2::client::handshake(io).await.map_err(|_| BAD)?;
    tokio::spawn(conn);
    Ok(client)
}

enum Method {
    Info,
    Usage,
    Prune,
}
impl Method {
    fn url(&self) -> &'static str {
        match self {
            Self::Info => "http://localhost/moby.buildkit.v1.Control/Info",
            Self::Usage => "http://localhost/moby.buildkit.v1.Control/DiskUsage",
            Self::Prune => "http://localhost/moby.buildkit.v1.Control/Prune",
        }
    }
}

pub(super) async fn info(client: &mut Client) -> Result<Info> {
    call(client, Method::Info, Query::default())
        .await?
        .ok_or(BAD.into())
}
pub(super) async fn usage(client: &mut Client, filter: Vec<String>) -> Result<Usage> {
    call(client, Method::Usage, Query { filter })
        .await?
        .ok_or(BAD.into())
}
// Do not allow a read query (including an empty protobuf) as a write body.
pub(super) async fn prune_one(client: &mut Client, single: Single) -> Result<Option<Row>> {
    if single.filter.is_empty() || single.keep_ns <= 0 {
        return Err(BAD.into());
    }
    call(client, Method::Prune, single).await
}

// Unary responses and a stream containing at most one acknowledged ID.
// An empty prune stream is distinct from a successful removal.
async fn call<M: Message + Default>(
    client: &mut Client,
    method: Method,
    query: impl Message,
) -> Result<Option<M>> {
    let req = ::http::Request::post(method.url())
        .header("content-type", "application/grpc")
        .header("te", "trailers")
        .body(())
        .map_err(|_| BAD)?;
    let mut frame = vec![0];
    frame.extend_from_slice(&(query.encoded_len() as u32).to_be_bytes());
    query.encode(&mut frame).map_err(|_| BAD)?;
    let (response, mut sender) = client.send_request(req, false).map_err(|_| BAD)?;
    sender.send_data(frame.into(), true).map_err(|_| BAD)?;
    let response = response.await.map_err(|_| BAD)?;
    if response.status() != 200
        || response.headers().get_all("content-type").iter().count() != 1
        || response.headers().get_all("grpc-status").iter().count() > 1
        || response
            .headers()
            .get("content-type")
            .is_none_or(|h| h != "application/grpc")
    {
        return Err(BAD.into());
    }
    let trailers_only = response.headers().get("grpc-status").cloned();
    let mut body = response.into_body();
    let mut data = Vec::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.map_err(|_| BAD)?;
        if data.len() + chunk.len() > MAX {
            return Err(BAD.into());
        }
        data.extend_from_slice(&chunk);
        body.flow_control()
            .release_capacity(chunk.len())
            .map_err(|_| BAD)?;
    }
    let trailers = body.trailers().await.map_err(|_| BAD)?;
    let status = match (trailers_only, trailers) {
        (Some(s), None) if data.is_empty() => s,
        (None, Some(t)) if t.get_all("grpc-status").iter().count() == 1 => {
            t.get("grpc-status").ok_or(BAD)?.clone()
        }
        _ => return Err(BAD.into()),
    };
    if status != "0" {
        return Err(BAD.into());
    }
    decode(&data)
}

fn decode<M: Message + Default>(data: &[u8]) -> Result<Option<M>> {
    if data.is_empty() {
        return Ok(None);
    }
    if data.len() < 5 || data[0] != 0 || data[1..5] != (data.len() as u32 - 5).to_be_bytes() {
        return Err(BAD.into());
    }
    Ok(Some(M::decode(&data[5..]).map_err(|_| BAD)?))
}
