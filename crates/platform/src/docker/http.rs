use serde_json::Value;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 32 * 1024;
const MAX_BODY: usize = 32 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub(super) enum Query<'a> {
    Version,
    Info,
    Usage,
    Containers,
    Dangling,
    Container(&'a str),
    Image(&'a str),
    Consumers(&'a str),
}

impl Query<'_> {
    fn path(self, minor: u32) -> Result<String, &'static str> {
        let suffix = match self {
            Self::Version => return Ok("/version".into()),
            _ if !matches!(minor, 51 | 52 | 56) => return Err("不支持此 Docker API 版本"),
            Self::Info => "info",
            Self::Usage if minor == 51 => "system/df",
            Self::Usage => "system/df?verbose=1",
            Self::Containers => "containers/json?all=1",
            Self::Dangling => {
                "images/json?all=1&filters=%7B%22dangling%22%3A%7B%22true%22%3Atrue%7D%7D"
            }
            Self::Image(id) | Self::Consumers(id) => {
                if !id
                    .strip_prefix("sha256:")
                    .is_some_and(super::report::digest)
                {
                    return Err("Docker 镜像标识无效");
                }
                if matches!(self, Self::Image(_)) {
                    return Ok(format!("/v1.{minor}/images/{id}/json"));
                }
                return Ok(format!("/v1.{minor}/containers/json?all=1&filters=%7B%22ancestor%22%3A%5B%22{id}%22%5D%7D"));
            }
            Self::Container(id) => {
                if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                    return Err("Docker 容器标识无效");
                }
                return Ok(format!("/v1.{minor}/containers/{id}/json"));
            }
        };
        Ok(format!("/v1.{minor}/{suffix}"))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Failure {
    Cancelled,
    Timeout,
    Disconnected,
    Status(u16),
    Invalid,
    BadQuery,
}

impl Failure {
    pub(super) fn transient(&self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Disconnected | Self::Status(408 | 429 | 500 | 502 | 503 | 504)
        )
    }
    pub(super) fn reason(&self) -> String {
        match self {
            Self::Status(n) => return format!("Docker 返回 HTTP {n}"),
            Self::Timeout => "Docker 查询超时",
            Self::Cancelled => "已取消 Docker 扫描",
            Self::Disconnected => "Docker 连接中断",
            Self::Invalid => "Docker 响应格式或完整性异常",
            Self::BadQuery => "Docker 查询参数无效",
        }
        .into()
    }
}

impl From<io::Error> for Failure {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            ErrorKind::TimedOut | ErrorKind::WouldBlock => Self::Timeout,
            ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
            | ErrorKind::NotConnected => Self::Disconnected,
            _ => Self::Invalid,
        }
    }
}

pub(super) fn get(
    stream: &mut UnixStream,
    minor: u32,
    query: Query<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, String> {
    attempt(stream, minor, query, cancelled).map_err(|e| e.reason())
}

/// Discard the socket on every error. Disk accounting visits the whole VM
/// and can take substantially longer than the small metadata requests.
pub(super) fn attempt(
    stream: &mut UnixStream,
    minor: u32,
    query: Query<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value, Failure> {
    let path = query.path(minor).map_err(|_| Failure::BadQuery)?;
    let budget = if matches!(query, Query::Usage) {
        30
    } else {
        15
    };
    let mut socket = Socket {
        stream,
        cancelled,
        deadline: Instant::now() + Duration::from_secs(budget),
    };
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nAccept: application/json\r\nConnection: keep-alive\r\n\r\n");
    if cancelled() {
        return Err(Failure::Cancelled);
    }
    // Darwin can report EINVAL when setting SO_RCVTIMEO on a closed peer.
    socket
        .stream
        .set_read_timeout(Some(POLL))
        .and_then(|()| socket.stream.set_write_timeout(Some(POLL)))
        .map_err(|e| {
            if e.kind() == ErrorKind::InvalidInput {
                Failure::Disconnected
            } else {
                e.into()
            }
        })?;
    socket.stream.write_all(request.as_bytes())?;
    let result = response(&mut BufReader::new(
        (&mut socket).take((2 * MAX_BODY) as u64),
    ));
    if cancelled() {
        return Err(Failure::Cancelled);
    }
    if Instant::now() >= socket.deadline {
        return Err(Failure::Timeout);
    }
    result
}

struct Socket<'a> {
    stream: &'a mut UnixStream,
    cancelled: &'a dyn Fn() -> bool,
    deadline: Instant,
}

impl Read for Socket<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while !(self.cancelled)() && Instant::now() < self.deadline {
            match self.stream.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                result => return result,
            }
        }
        Err(ErrorKind::TimedOut.into())
    }
}

enum Framing {
    Length(usize),
    Chunked,
}

fn framing(head: &[u8]) -> Result<Framing, Failure> {
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut response = httparse::Response::new(&mut headers);
    let parsed = response.parse(head).map_err(|_| Failure::Invalid)?;
    if parsed != httparse::Status::Complete(head.len()) {
        return Err(Failure::Invalid);
    }
    let code = response.code.ok_or(Failure::Invalid)?;
    if code != 200 {
        return Err(Failure::Status(code));
    }
    let mut framing = None;
    for header in response.headers.iter() {
        let next = if header.name.eq_ignore_ascii_case("content-length") {
            if !header.value.iter().all(u8::is_ascii_digit) {
                return Err(Failure::Invalid);
            }
            let size = std::str::from_utf8(header.value)
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or(Failure::Invalid)?;
            Framing::Length(size)
        } else if header.name.eq_ignore_ascii_case("transfer-encoding") {
            if !header.value.eq_ignore_ascii_case(b"chunked") {
                return Err(Failure::Invalid);
            }
            Framing::Chunked
        } else {
            continue;
        };
        if framing.replace(next).is_some() {
            return Err(Failure::Invalid);
        }
    }
    framing.ok_or(Failure::Invalid)
}

fn line(reader: &mut impl BufRead, buf: &mut Vec<u8>) -> io::Result<usize> {
    let limit = (MAX_HEAD - buf.len()) as u64;
    let n = reader.take(limit).read_until(b'\n', buf)?;
    if (n as u64) < limit && (n == 0 || !buf.ends_with(b"\n")) {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    if n < 2 || !buf.ends_with(b"\r\n") {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(n)
}

fn append(reader: &mut impl Read, body: &mut Vec<u8>, n: usize) -> io::Result<()> {
    if n > MAX_BODY - body.len() {
        return Err(ErrorKind::InvalidData.into());
    }
    if reader.take(n as u64).read_to_end(body)? != n {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

fn response(reader: &mut BufReader<impl Read>) -> Result<Value, Failure> {
    parse_reply(reader, false)
}

fn parse_reply(reader: &mut BufReader<impl Read>, no_content: bool) -> Result<Value, Failure> {
    let mut head = Vec::new();
    while line(reader, &mut head)? != 2 {}
    if no_content {
        let mut headers = [httparse::EMPTY_HEADER; 64];
        let mut reply = httparse::Response::new(&mut headers);
        if reply.parse(&head).map_err(|_| Failure::Invalid)?
            != httparse::Status::Complete(head.len())
        {
            return Err(Failure::Invalid);
        }
        if reply.code != Some(204) {
            return Err(Failure::Status(reply.code.ok_or(Failure::Invalid)?));
        }
        if !reader.buffer().is_empty()
            || reply.headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("transfer-encoding")
                    || (h.name.eq_ignore_ascii_case("content-length") && h.value != b"0")
            })
        {
            return Err(Failure::Invalid);
        }
        return Ok(Value::Null);
    }
    let mut body = Vec::new();
    match framing(&head)? {
        Framing::Length(n) => append(reader, &mut body, n)?,
        Framing::Chunked => loop {
            head.clear();
            line(reader, &mut head)?;
            let Ok(httparse::Status::Complete((_, size))) = httparse::parse_chunk_size(&head)
            else {
                return Err(Failure::Invalid);
            };
            if !head[0].is_ascii_hexdigit() || size > MAX_BODY as u64 {
                return Err(Failure::Invalid);
            }
            if size == 0 {
                head.clear();
                while line(reader, &mut head)? != 2 {}
                let mut trailers = [httparse::EMPTY_HEADER; 64];
                if !matches!(
                    httparse::parse_headers(&head, &mut trailers),
                    Ok(httparse::Status::Complete(_))
                ) {
                    return Err(Failure::Invalid);
                }
                break;
            }
            append(reader, &mut body, size as usize)?;
            let mut end = [0; 2];
            reader.read_exact(&mut end)?;
            if end != *b"\r\n" {
                return Err(Failure::Invalid);
            }
        },
    }
    if !reader.buffer().is_empty() {
        return Err(Failure::Invalid);
    }
    super::strict::decode(&body).map_err(|_| Failure::Invalid)
}

// This write has no retry path. Its caller rechecks the complete inventory
// before dispatch and accounts for a lost response separately afterwards.
pub(super) fn delete_one(
    stream: &mut UnixStream,
    minor: u32,
    key: &str,
    cancelled: &dyn Fn() -> bool,
    dispatched: &std::cell::Cell<bool>,
) -> Result<Value, Failure> {
    if !matches!(minor, 51 | 52 | 56) || dispatched.get() {
        return Err(Failure::BadQuery);
    }
    let (path, no_content) = match key.split_once(':') {
        Some(("containers", id)) if super::report::digest(id) => (
            format!("containers/{id}?force=false&v=false&link=false"),
            true,
        ),
        Some(("images", id))
            if id
                .strip_prefix("sha256:")
                .is_some_and(super::report::digest) =>
        {
            (format!("images/{id}?force=false&noprune=true"), false)
        }
        _ => return Err(Failure::BadQuery),
    };
    let request = format!("DELETE /v1.{minor}/{path} HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream.set_read_timeout(Some(POLL))?;
    stream.set_write_timeout(Some(POLL))?;
    if cancelled() {
        return Err(Failure::Cancelled);
    }
    dispatched.set(true);
    stream.write_all(request.as_bytes())?;
    let mut socket = Socket {
        stream,
        cancelled,
        deadline: Instant::now() + Duration::from_secs(30),
    };
    parse_reply(
        &mut BufReader::new((&mut socket).take((2 * MAX_BODY) as u64)),
        no_content,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Shutdown;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn interrupted_headers_are_distinct_from_bad_framing() {
        for header in [
            "HTTP/1.1 200 OK\r\nContent-Length: 3\r\n",
            "HTTP/1.1 200 OK\r\nCont",
        ] {
            assert_eq!(
                response(&mut BufReader::new(header.as_bytes())),
                Err(Failure::Disconnected)
            );
        }
        for header in ["HTTP/1.1 200 OK\n".to_owned(), "X".repeat(MAX_HEAD)] {
            assert_eq!(
                response(&mut BufReader::new(header.as_bytes())),
                Err(Failure::Invalid)
            );
        }
    }

    #[test]
    fn fixed_queries_share_the_verified_connection() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let id = "fe01".repeat(16);
        let inspect = format!("/v1.56/containers/{id}/json");
        for (minor, query, path) in [
            (0, Query::Version, "/version"),
            (51, Query::Info, "/v1.51/info"),
            (51, Query::Usage, "/v1.51/system/df"),
            (52, Query::Usage, "/v1.52/system/df?verbose=1"),
            (56, Query::Usage, "/v1.56/system/df?verbose=1"),
            (56, Query::Containers, "/v1.56/containers/json?all=1"),
            (
                56,
                Query::Dangling,
                "/v1.56/images/json?all=1&filters=%7B%22dangling%22%3A%7B%22true%22%3Atrue%7D%7D",
            ),
            (56, Query::Container(&id), &inspect),
        ] {
            server
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n[]")
                .unwrap();
            assert_eq!(
                get(&mut client, minor, query, &|| false).unwrap(),
                serde_json::json!([])
            );
            let mut lines = BufReader::new(&server).lines().map(Result::unwrap);
            assert_eq!(lines.next().unwrap(), format!("GET {path} HTTP/1.1"));
            assert!(lines
                .take_while(|s| !s.is_empty())
                .any(|s| s.eq_ignore_ascii_case("Connection: keep-alive")));
        }
    }

    #[test]
    fn invalid_requests_and_cancellation_send_nothing() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        for id in ["abc", &"A".repeat(64), &format!("{}\r\n", "a".repeat(62))] {
            assert!(get(&mut client, 56, Query::Container(id), &|| false).is_err());
        }
        assert!(get(&mut client, 53, Query::Info, &|| false).is_err());
        assert!(get(&mut client, 0, Query::Version, &|| true).is_err());
        drop(client);
        assert_eq!(server.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn reads_chunk_extensions_and_trailers_then_the_next_reply() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        for (value, trailer) in [(1, "X-Test: 1\r\n"), (2, "")] {
            write!(server, "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1;x=y\r\n[\r\n2\r\n{value}]\r\n0\r\n{trailer}\r\n").unwrap();
            assert_eq!(
                get(&mut client, 56, Query::Usage, &|| false).unwrap(),
                serde_json::json!([value])
            );
        }
    }

    #[test]
    fn never_accepts_partial_results_or_exposes_raw_errors() {
        for reply in [
            "404 secret\r\nContent-Length: 8\r\n\r\n\"secret\"",
            "200 OK\r\nContent-Length: 9\r\n\r\n[]",
            "200 OK\r\nContent-Length: 6\r\n\r\nsecret",
            "200 OK\r\nContent-Length: 33554433\r\n\r\n",
            "200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n[]",
            "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[]\r\n",
            "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[]\r\n0\r\n",
            "200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[]XX0\r\n\r\n",
            "200 OK\r\nTransfer-Encoding: chunked\r\n\r\nFFFFFFFFFFFFFFFF\r\n",
        ] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            write!(server, "HTTP/1.1 {reply}").unwrap();
            server.shutdown(Shutdown::Write).unwrap();
            let error = get(&mut client, 56, Query::Info, &|| false).unwrap_err();
            assert!(!error.contains("secret"));
        }
    }

    #[test]
    fn cancellation_interrupts_a_stalled_response() {
        let (mut client, mut server) = UnixStream::pair().unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let cancelled = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                server.read_exact(&mut [0]).unwrap();
                server.write_all(b"HTTP/1.1 200 OK\r\n").unwrap();
                cancelled.store(true, Ordering::Release);
            });
            let result = get(&mut client, 56, Query::Usage, &|| {
                cancelled.load(Ordering::Acquire)
            });
            assert_eq!(result.unwrap_err(), "已取消 Docker 扫描");
        });
    }
}
