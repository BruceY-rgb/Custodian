use super::*;
use std::io::{BufRead, BufReader, Write};

const INFO: &str = r#"{"ID":"local"}"#;
const DF: &str = r#"{"BuildCacheUsage":{}}"#;

fn scripted(replies: Vec<(u16, &'static str)>) -> UnixStream {
    let (client, server) = UnixStream::pair().unwrap();
    std::thread::spawn(move || {
        let mut io = BufReader::new(server);
        for (code, body) in replies {
            loop {
                let mut line = String::new();
                if io.read_line(&mut line).unwrap() == 0 {
                    return;
                }
                if line == "\r\n" {
                    break;
                }
            }
            write!(
                io.get_mut(),
                "HTTP/1.1 {code} Status\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    client
}

fn reader<'a>(
    socket: UnixStream,
    connect: &'a dyn Fn() -> Result<UnixStream>,
    key: &'a str,
) -> Reader<'a> {
    Reader {
        socket: Some(socket),
        connect,
        key,
        minor: 56,
        stop: &|| false,
        notices: vec![],
        retries_left: 2,
    }
}

#[test]
fn retry_checks_engine_and_reports_recovery() {
    let key = engine_key(&serde_json::from_str(INFO).unwrap()).unwrap();
    let connect = || Ok(scripted(vec![(200, INFO), (200, DF)]));
    for first in [scripted(vec![(503, "private")]), scripted(vec![])] {
        let mut r = reader(first, &connect, &key);
        assert!(r.get(Query::Usage).unwrap()["BuildCacheUsage"].is_object());
        assert_eq!(r.retries_left, 1);
        assert_eq!(r.notices.len(), 1);
        assert!(!r.notices[0].contains("private"));
    }
    let mut r = reader(scripted(vec![(503, "")]), &connect, "other");
    assert!(r.get(Query::Usage).unwrap_err().contains("引擎已变化"));
}

#[test]
fn no_retry_of_denial_wrong_schema_invalid_json_or_cancel() {
    let never = || panic!("unexpected retry");
    for (status, body) in [
        (403, "private"),
        (200, "{}"),
        (200, r#"{"Images":[]}"#),
        (200, "{"),
    ] {
        let mut r = reader(scripted(vec![(status, body)]), &never, "");
        let error = r.get(Query::Usage).unwrap_err();
        assert!(error.contains("空间清单") && !error.contains("private"));
        assert_eq!(r.retries_left, 2);
    }
    let mut r = reader(scripted(vec![]), &never, "");
    r.stop = &|| true;
    assert!(r.get(Query::Usage).unwrap_err().contains("取消"));
    assert!(accepts(Query::Usage, 51, &serde_json::json!({"Images":[]})));
}

#[test]
fn persistent_failure_is_bounded_and_optional_lists_stay_unknown() {
    let key = engine_key(&serde_json::from_str(INFO).unwrap()).unwrap();
    let connect = || Ok(scripted(vec![(200, INFO), (503, "")]));
    let mut r = reader(scripted(vec![(503, "")]), &connect, &key);
    assert!(r.get(Query::Containers).unwrap().is_null());
    assert_eq!(r.retries_left, 1);
    assert!(r.notices[0].contains("503"));
    assert!(r.get(Query::Dangling).unwrap().is_null());
    assert_eq!(r.retries_left, 0);
    assert!(r.get(Query::Usage).unwrap_err().contains("503"));
    assert!(Failure::Timeout.transient());
}
