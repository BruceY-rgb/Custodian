use super::*;
use std::io::{Read, Write};

fn image() -> Value {
    json!({"key":format!("images:sha256:{}","b".repeat(64)), "state":"protected", "tagged":true,
      "aliases":["demo:v1"], "unreferenced":true, "bytes":80, "uniqueBytes":41, "refs":0, "refKeys":[]})
}
fn container() -> Value {
    json!({"key":format!("containers:{}","a".repeat(64)), "state":"protected","containerState":"exited",
        "name":"demo", "at":1, "finishedAt":"time","refKeys":[image()["key"]],"bytes":17})
}
fn groups() -> Value {
    json!([{"kind":"images","rows":[image()]},{"kind":"containers","rows":[container()]},
      {"kind":"volumes","rows":[{"key":"volumes:local:data"}]}])
}
#[test]
fn recommendation_is_not_manual_consent() {
    let mut list = groups();
    assert_eq!(candidates(&mut list).len(), 2);
    for index in [0, 1] {
        assert_eq!(list[index]["rows"][0]["deletion"], "manual");
    }
    assert!(list[2]["rows"][0]["deletion"].is_null());
    let mut row = image();
    row["aliases"] = json!([]);
    row["tagged"] = json!(false);
    row["state"] = json!("review");
    row["dangling"] = json!(true);
    row["multiPlatform"] = json!(false);
    assert_eq!(policy("images", &row), Some("recommended"));
    for (field, v) in [
        ("refs", json!(1)),
        ("refKeys", json!(["containers:x"])),
        ("state", json!("unknown")),
        ("multiPlatform", json!(true)),
        ("uniqueBytes", Value::Null),
    ] {
        let mut changed = row.clone();
        changed[field] = v;
        assert_eq!(policy("images", &changed), None);
    }
    for field in ["containerState", "finishedAt", "refKeys", "bytes"] {
        let mut changed = container();
        changed[field] = Value::Null;
        assert_eq!(policy("containers", &changed), None);
    }
    let mut list = groups();
    list[2]["warning"] = json!("incomplete");
    assert!(candidates(&mut list).is_empty());
}

#[test]
fn last_check_rejects_restart_and_retag() {
    let mut data = json!({"Id":"a".repeat(64),"Name":"/demo","State":{"Status":"exited","Running":false,
        "Paused":false,"Restarting":false,"Dead":false,"FinishedAt":"time"}});
    assert!(unchanged(&container(), &data));
    data["State"]["Running"] = json!(true);
    assert!(!unchanged(&container(), &data));
    data["State"]["Running"] = json!(false);
    data["State"]["FinishedAt"] = json!("another");
    assert!(!unchanged(&container(), &data));
    let mut data =
        json!({"Id":format!("sha256:{}","b".repeat(64)), "RepoTags":["demo:v1"],"RepoDigests":[]});
    assert!(unchanged(&image(), &data));
    data["RepoTags"] = json!(["demo:v2"]);
    assert!(!unchanged(&image(), &data));
}

#[test]
fn one_non_forced_request_and_verified_receipt_only() {
    let before = json!({"groups":groups()});
    for (index, row) in [image(), container()].into_iter().enumerate() {
        let key = row["key"].as_str().unwrap();
        let id = key.split_once(':').unwrap().1;
        let (mut client, mut server) = UnixStream::pair().unwrap();
        let (path, reply) = if index == 1 {
            (
                format!("containers/{id}?force=false&v=false&link=false"),
                "HTTP/1.1 204 No Content\r\n\r\n".to_owned(),
            )
        } else {
            let body = json!([{"Untagged":"demo:v1"},{"Deleted":id}]).to_string();
            (
                format!("images/{id}?force=false&noprune=true"),
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ),
            )
        };
        server.write_all(reply.as_bytes()).unwrap();
        let sent = Cell::new(false);
        let ok = http::delete_one(&mut client, 56, key, &|| false, &sent).unwrap();
        assert!(sent.get());
        assert!(http::delete_one(&mut client, 56, key, &|| false, &sent).is_err());
        drop(client);
        let mut request = String::new();
        server.read_to_string(&mut request).unwrap();
        assert_eq!(request.matches("DELETE ").count(), 1);
        assert!(request.starts_with(&format!("DELETE /v1.56/{path} HTTP/1.1\r\n")));
        let mut after = before.clone();
        after["groups"][index]["rows"] = json!([]);
        assert_eq!(
            receipt(&row, &before, Ok(ok.clone()), Some(&after))["status"],
            "removed"
        );
        assert_eq!(
            receipt(&row, &before, Err(Failure::Disconnected), Some(&after))["status"],
            "unknown"
        );
        assert_eq!(
            receipt(&row, &before, Err(Failure::Status(409)), Some(&before))["status"],
            "skipped"
        );
        after["groups"][2]["rows"] = json!([]);
        assert_eq!(
            receipt(&row, &before, Ok(ok), Some(&after))["status"],
            "unknown"
        );
    }
}

#[test]
fn invalid_id_volume_or_cancellation_cannot_write() {
    let (mut client, mut server) = UnixStream::pair().unwrap();
    for key in [
        "images:short",
        "containers:../prune",
        "images:sha256:bad?force=1",
        "volumes:local:data",
        "cache:key",
    ] {
        assert!(http::delete_one(&mut client, 56, key, &|| false, &Cell::new(false)).is_err());
    }
    let sent = Cell::new(false);
    assert!(http::delete_one(
        &mut client,
        56,
        image()["key"].as_str().unwrap(),
        &|| true,
        &sent
    )
    .is_err());
    assert!(!sent.get());
    drop(client);
    assert_eq!(server.read(&mut [0; 1]).unwrap(), 0);
}

#[test]
fn additional_digest_must_be_for_the_same_repository_and_id() {
    let mut row = image();
    row["tagCount"] = json!(2);
    row["aliases"] = json!(["demo:v1", "mirror:v1"]);
    let id = format!("sha256:{}", "b".repeat(64));
    let mut data = json!({"Id":id,"RepoTags":["demo:v1","mirror:v1"],"RepoDigests":[]});
    for name in [
        format!("other@{id}"),
        "demo@sha256:123".to_owned(),
        "mirror:v2".to_owned(),
    ] {
        data["RepoDigests"] = json!([name]);
        assert!(report::reconcile_aliases(&mut row, &data).is_none());
    }
    data["RepoDigests"] = json!([format!("mirror@{id}")]);
    assert!(report::reconcile_aliases(&mut row, &data).is_some());
    assert!(unchanged(&row, &data));
    data["RepoTags"] = json!(["mirror:v1"]);
    assert!(report::reconcile_aliases(&mut row, &data).is_none());
}
