mod common;

use bridge_core::notion::{ClientOptions, Failure, Response};
use bridge_core::Error;
use common::{reply, Scripted};
use serde_json::json;

type Outcome = Result<Response, Failure>;

fn ok(id: &str) -> Outcome {
    Ok(reply(200, &json!({ "id": id })))
}

fn status(code: u16) -> Outcome {
    Ok(reply(code, &json!({ "message": "bad" })))
}

fn limited(retry_after: &str) -> Outcome {
    Ok(Response { retry_after: Some(retry_after.to_owned()), ..reply(429, &json!({})) })
}

fn timeout() -> Outcome {
    Err(Failure::NoAnswer("slow".to_owned()))
}

fn refused() -> Outcome {
    Err(Failure::NotSent("connection refused".to_owned()))
}

fn client(outcomes: Vec<Outcome>) -> bridge_core::notion::Client {
    Scripted::client(outcomes, ClientOptions::default())
}

#[test]
fn reads_retry_through_server_errors() {
    let client = client(vec![status(502), ok("p")]);
    assert_eq!(client.get_page("p").unwrap(), json!({ "id": "p" }));
    assert_eq!(client.request_count(), 2);
}

#[test]
fn writes_do_not_repeat_after_a_server_error_or_a_timeout() {
    let gateway = client(vec![status(504), ok("dup")]);
    assert!(matches!(gateway.create_page("parent", "Title", None), Err(Error::Notion { .. })));
    assert_eq!(gateway.request_count(), 1);

    let slow = client(vec![timeout(), ok("dup")]);
    let block = json!({ "type": "divider", "divider": {} });
    assert!(matches!(slow.append_children("b", &[block]), Err(Error::Notion { .. })));
    assert_eq!(slow.request_count(), 1);
}

#[test]
fn writes_retry_when_never_sent_or_rate_limited() {
    for first in [refused(), limited("2")] {
        let client = client(vec![first, ok("p")]);
        assert_eq!(client.create_page("parent", "Title", None).unwrap(), json!({ "id": "p" }));
        assert_eq!(client.request_count(), 2);
    }
}

#[test]
fn retry_after_as_a_date_is_understood() {
    let client = client(vec![limited("Wed, 21 Oct 2015 07:28:00 GMT"), ok("p")]);
    assert_eq!(client.get_page("p").unwrap(), json!({ "id": "p" }));
}

#[test]
fn a_network_failure_becomes_a_notion_error_once_the_attempts_run_out() {
    let options = ClientOptions { max_attempts: 2, ..Default::default() };
    let client = Scripted::client(vec![refused(), refused()], options);
    assert!(matches!(client.get_page("p"), Err(Error::Notion { status: None, .. })));
    assert_eq!(client.request_count(), 2);
}

#[test]
fn a_failed_upload_send_becomes_a_notion_error() {
    let client = client(vec![ok("u1"), timeout()]);
    assert!(matches!(client.upload_file("a.png", "image/png", b"x"), Err(Error::Notion { .. })));
}

#[test]
fn the_http_status_rides_on_the_error() {
    let client = client(vec![status(400)]);
    assert_eq!(client.create_page("parent", "Title", None).unwrap_err().status(), Some(400));
}

#[test]
fn a_truncated_cache_entry_is_refetched_and_repaired() {
    let dir = tempfile::tempdir().unwrap();
    let options = ClientOptions { cache_dir: Some(dir.path().to_owned()), ..Default::default() };
    let client = Scripted::client(vec![ok("p"), ok("p")], options);
    client.get_page("p").unwrap();
    let entry = std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().path();
    std::fs::write(entry, r#"{"id": "p"#).unwrap();

    assert_eq!(client.get_page("p").unwrap(), json!({ "id": "p" }));
    assert_eq!(client.request_count(), 2);
    assert_eq!(client.get_page("p").unwrap(), json!({ "id": "p" }));
    assert_eq!((client.request_count(), client.cache_hits()), (2, 1));
}
