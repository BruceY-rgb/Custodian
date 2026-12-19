// gRPC framing over two in-memory pipes. Neither side can reach Desktop.
use super::*;
use prost::Message;
use std::{
    cell::Cell,
    sync::{Arc, Mutex},
};
use wire::{Row, Usage};

fn leaf() -> Row {
    let stamp = || Some(wire::Stamp::decode(&[8u8, 1][..]).unwrap());
    Row {
        id: "a".repeat(25),
        created: stamp(),
        last: stamp(),
        kind: "regular".into(),
        size: 1024,
        uses: 1,
        ..Default::default()
    }
}
#[test]
fn no_partial_ids_injection_or_unverified_targets() {
    let row = Record::try_from(leaf()).unwrap();
    let now = super::super::now() * 1_000_000;
    assert!(request(&row, now).is_ok());
    for invalid in [
        Record {
            id: "b".repeat(12),
            ..row.clone()
        },
        Record {
            id: format!("{},", "b".repeat(24)),
            ..row.clone()
        },
        Record {
            kind: "exec.cachemount".into(),
            ..row.clone()
        },
        Record {
            kind: "regular,mutable".into(),
            ..row.clone()
        },
        Record {
            in_use: true,
            ..row.clone()
        },
        Record {
            mutable: true,
            ..row.clone()
        },
        Record {
            shared: true,
            ..row.clone()
        },
        Record {
            last_ns: None,
            ..row.clone()
        },
        Record {
            last_ns: Some(now - 604800_000_000_000),
            ..row.clone()
        },
        Record {
            size: 0,
            ..row.clone()
        },
    ] {
        assert!(request(&invalid, now).is_err())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Success,
    NewChild,
    Revoked,
    TooMany,
    Unsupported,
    Conflict,
    WrongReceipt,
    DoubleReceipt,
    NoMatch,
}

#[derive(Message)]
struct Captured {
    #[prost(string, repeated, tag = "1")]
    filters: Vec<String>,
    #[prost(bool, tag = "2")]
    all: bool,
    #[prost(int64, tag = "3")]
    keep: i64,
}

fn framed(message: impl Message) -> Vec<u8> {
    let mut frame = vec![0];
    frame.extend_from_slice(&(message.encoded_len() as u32).to_be_bytes());
    message.encode(&mut frame).unwrap();
    frame
}

async fn exercise(case: Case) {
    let (a, b) = tokio::io::duplex(65536);
    let writes = Arc::new(Mutex::new(Vec::new()));
    let captured = writes.clone();
    let server = tokio::spawn(async move {
        let mut server = h2::server::handshake(b).await.unwrap();
        while let Some(Ok((req, mut reply))) = server.accept().await {
            let captured = captured.clone();
            tokio::spawn(async move {
                let (head, mut body) = req.into_parts();
                let mut data = Vec::new();
                while let Some(chunk) = body.data().await {
                    data.extend_from_slice(&chunk.unwrap())
                }
                let single = Captured::decode(&data[5..]).unwrap();
                let mut target = leaf();
                let bytes = match head.uri.path() {
                    "/moby.buildkit.v1.Control/Info" => framed(wire::Info {
                        buildkit: Some(wire::Version {
                            version: if case == Case::Unsupported {
                                "v0.33.0"
                            } else {
                                "v0.34.0"
                            }
                            .into(),
                        }),
                    }),
                    "/moby.buildkit.v1.Control/DiskUsage" => {
                        let mut records = vec![target];
                        if (single.filters.is_empty() && case == Case::NewChild)
                            || case == Case::TooMany
                        {
                            records.push(Row {
                                id: "b".repeat(25),
                                parents: vec!["a".repeat(25)],
                                ..leaf()
                            })
                        }
                        framed(Usage { records })
                    }
                    "/moby.buildkit.v1.Control/Prune" => {
                        captured.lock().unwrap().push(single);
                        target.kind.clear();
                        if case == Case::WrongReceipt {
                            target.mutable = true;
                            target.size += 1
                        }
                        match case {
                            Case::NoMatch => vec![],
                            Case::DoubleReceipt => framed(target).repeat(2),
                            _ => framed(target),
                        }
                    }
                    _ => panic!(),
                };
                let headers = ::http::Response::builder()
                    .header("content-type", "application/grpc")
                    .body(())
                    .unwrap();
                let mut stream = reply.send_response(headers, false).unwrap();
                for part in bytes.chunks(13) {
                    stream
                        .send_data(bytes::Bytes::copy_from_slice(part), false)
                        .unwrap()
                }
                let mut trailers = ::http::HeaderMap::new();
                trailers.insert("grpc-status", "0".parse().unwrap());
                if case == Case::Conflict {
                    trailers.append("grpc-status", "13".parse().unwrap());
                }
                stream.send_trailers(trailers).unwrap();
            });
        }
    });
    let (mut client, connection) = h2::client::handshake(a).await.unwrap();
    tokio::spawn(connection);
    let record = Record::try_from(leaf()).unwrap();
    let sent = Cell::new(false);
    let target = Target {
        record: &record,
        graph: std::slice::from_ref(&record),
        dispatched: &sent,
    };
    let reply = target.apply(&mut client, || case != Case::Revoked).await;
    server.abort();
    let writes = writes.lock().unwrap();
    let allowed = matches!(
        case,
        Case::Success | Case::WrongReceipt | Case::DoubleReceipt | Case::NoMatch
    );
    assert_eq!(sent.get(), allowed, "{case:?}");
    assert_eq!(writes.len(), usize::from(allowed), "{case:?}");
    if allowed {
        assert_eq!(
            writes[0].filters,
            ["id==aaaaaaaaaaaaaaaaaaaaaaaaa,immutable,private,type==regular"]
        );
        assert!(!writes[0].all);
        assert_eq!(writes[0].keep, 604801000000000);
    }
    match case {
        Case::Success => assert_eq!(reply.unwrap(), Some(record.id)),
        Case::NoMatch => assert_eq!(reply.unwrap(), None),
        _ => assert!(reply.is_err(), "{case:?}"),
    }
}

#[test]
fn only_a_single_verified_leaf_reaches_the_mock_and_conflicting_responses_fail_closed() {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            for case in [
                Case::Success,
                Case::NewChild,
                Case::Revoked,
                Case::TooMany,
                Case::Unsupported,
                Case::Conflict,
                Case::WrongReceipt,
                Case::DoubleReceipt,
                Case::NoMatch,
            ] {
                tokio::time::timeout(Duration::from_secs(3), exercise(case))
                    .await
                    .unwrap();
            }
        })
}
