use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;
use crate::testutil::utc;

const URL_SECRET: &str = "s3cr3t-t0ken";

fn mark(entry: &str, hours: i64) -> HourMark {
    HourMark {
        entry_id: entry.into(),
        started_at: utc("2026-10-06T01:00:00Z"),
        hours,
    }
}

fn with_url(dir: &Path, url: &str) -> Webhook {
    let mut w = Webhook::load(dir);
    w.set_url(Some(url)).unwrap();
    w
}

fn fake_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/hook/{URL_SECRET}")
}

#[test]
fn payload_has_exactly_the_agreed_fields() {
    let body: serde_json::Value = serde_json::from_str(&payload(&mark("e1", 3))).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "event": "partimer.hour_reached",
            "hours": 3,
            "startedAt": "2026-10-06T01:00:00Z",
        })
    );
}

#[test]
fn url_must_be_http_or_https_with_a_host() {
    assert_eq!(
        validate_url("  https://example.com/hook  ").unwrap(),
        "https://example.com/hook"
    );
    assert!(validate_url("http://127.0.0.1:9/x").is_ok());
    for bad in [
        "",
        "example.com/hook",
        "ftp://x/y",
        "https://",
        "https:///x",
        "https://a b/c",
    ] {
        assert!(validate_url(bad).is_err(), "{bad:?}");
    }
    // Errors never repeat what was typed.
    let err = validate_url(&format!("nope://{URL_SECRET}")).unwrap_err();
    assert!(!err.contains(URL_SECRET));
}

#[test]
fn mask_keeps_only_scheme_and_host() {
    assert_eq!(
        mask(&format!("https://hooks.example.com/api/{URL_SECRET}?k=v")),
        "https://hooks.example.com/••••"
    );
    assert_eq!(
        mask(&format!("https://user:{URL_SECRET}@example.com/x")),
        "https://example.com/••••"
    );
    assert_eq!(mask("http://127.0.0.1:8080"), "http://127.0.0.1:8080/••••");
}

#[test]
fn delivery_debug_output_hides_the_url() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    let d = w.on_tick(Some(&mark("e1", 1))).unwrap();
    assert!(!format!("{d:?}").contains(URL_SECRET));
}

#[test]
fn each_hour_of_an_entry_is_sent_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    assert_eq!(w.on_tick(None), None);
    let first = w.on_tick(Some(&mark("e1", 1))).unwrap();
    assert_eq!(first.hours, 1);
    assert_eq!(w.on_tick(Some(&mark("e1", 1))), None, "same hour again");
    assert_eq!(w.on_tick(Some(&mark("e1", 2))).unwrap().hours, 2);
    // Several hours went by unseen (sleep): only the newest is sent.
    assert_eq!(w.on_tick(Some(&mark("e1", 5))).unwrap().hours, 5);
    assert_eq!(w.on_tick(Some(&mark("e1", 3))), None, "never back down");
    // A new entry starts again from hour 1.
    assert_eq!(w.on_tick(Some(&mark("e2", 1))).unwrap().hours, 1);
}

#[test]
fn a_restart_never_sends_the_same_hour_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    assert!(w.on_tick(Some(&mark("e1", 2))).is_some());
    drop(w);
    let mut w = Webhook::load(dir.path());
    assert_eq!(w.on_tick(Some(&mark("e1", 2))), None);
    // Started late, three hours later: just the newest.
    assert_eq!(w.on_tick(Some(&mark("e1", 5))).unwrap().hours, 5);
}

#[test]
fn without_a_url_nothing_is_sent_or_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    assert!(!w.configured());
    assert_eq!(w.on_tick(Some(&mark("e1", 1))), None);
    assert_eq!(w.on_tick(Some(&mark("e1", 3))), None);
    assert!(!dir.path().join(FILE).exists());
    // Setting a URL later sends no backlog; the next hour goes out.
    w.set_url(Some(&fake_url(9))).unwrap();
    assert_eq!(w.on_tick(Some(&mark("e1", 3))), None);
    assert_eq!(w.on_tick(Some(&mark("e1", 4))).unwrap().hours, 4);
    // Cleared: nothing more.
    w.set_url(None).unwrap();
    assert!(w.masked_url().is_none());
    assert_eq!(w.on_tick(Some(&mark("e1", 5))), None);
}

#[test]
fn an_invalid_url_keeps_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), "https://a.example/x");
    assert!(w.set_url(Some("not a url")).is_err());
    assert_eq!(w.masked_url().as_deref(), Some("https://a.example/••••"));
}

#[test]
fn the_url_stays_out_of_data_json() {
    let dir = tempfile::tempdir().unwrap();
    with_url(dir.path(), &fake_url(9));
    assert!(!dir.path().join("data.json").exists());
    let stored = std::fs::read_to_string(dir.path().join(FILE)).unwrap();
    assert!(stored.contains(URL_SECRET));
}

#[cfg(unix)]
#[test]
fn the_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    with_url(dir.path(), &fake_url(9));
    let mode = std::fs::metadata(dir.path().join(FILE))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

// ---- sending, to a fake receiver on 127.0.0.1 ----

struct Received {
    request_line: String,
    headers: Vec<String>,
    body: String,
}

/// Answer each connection with the next status in `statuses`, reporting what arrived.
fn fake_receiver(statuses: Vec<u16>) -> (u16, mpsc::Receiver<Received>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for status in statuses {
            let Ok((stream, _)) = listener.accept() else {
                return;
            };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut headers = Vec::new();
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                let h = h.trim_end().to_string();
                if h.is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                headers.push(h);
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let mut stream = stream;
            let extra = if status == 302 {
                "Location: http://127.0.0.1:9/elsewhere\r\n"
            } else {
                ""
            };
            write!(
                stream,
                "HTTP/1.1 {status} X\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let _ = tx.send(Received {
                request_line: request_line.trim_end().to_string(),
                headers,
                body: String::from_utf8(body).unwrap(),
            });
        }
    });
    (port, rx)
}

fn quick() -> Retry {
    Retry {
        attempts: 3,
        delays: vec![Duration::from_millis(20)],
        timeout: Duration::from_secs(5),
    }
}

fn delivery_to(port: u16, hours: i64) -> Delivery {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(port));
    w.on_tick(Some(&mark("e1", hours))).unwrap()
}

#[test]
fn posts_json_to_the_url() {
    let (port, rx) = fake_receiver(vec![204]);
    deliver(&delivery_to(port, 2), &quick()).unwrap();
    let got = rx.recv().unwrap();
    assert_eq!(
        got.request_line,
        format!("POST /hook/{URL_SECRET} HTTP/1.1")
    );
    assert!(
        got.headers
            .iter()
            .any(|h| h.eq_ignore_ascii_case("content-type: application/json")),
        "{:?}",
        got.headers
    );
    let body: serde_json::Value = serde_json::from_str(&got.body).unwrap();
    assert_eq!(body["event"], "partimer.hour_reached");
    assert_eq!(body["hours"], 2);
    assert_eq!(body["startedAt"], "2026-10-06T01:00:00Z");
    assert!(rx.try_recv().is_err(), "sent once");
}

#[test]
fn retries_a_few_times_then_succeeds() {
    let (port, rx) = fake_receiver(vec![500, 503, 200]);
    deliver(&delivery_to(port, 1), &quick()).unwrap();
    assert_eq!(rx.iter().take(3).count(), 3);
}

#[test]
fn gives_up_after_the_last_attempt_without_naming_the_url() {
    let (port, rx) = fake_receiver(vec![500, 500, 500, 200]);
    let err = deliver(&delivery_to(port, 1), &quick()).unwrap_err();
    assert_eq!(err, "HTTP 500");
    assert_eq!(rx.iter().take(3).count(), 3);
    assert!(
        rx.recv_timeout(Duration::from_millis(200)).is_err(),
        "no 4th try"
    );
}

#[test]
fn an_unreachable_receiver_fails_quietly() {
    // Bind and drop: nothing listens on this port any more.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let err = deliver(&delivery_to(port, 1), &quick()).unwrap_err();
    assert!(
        !err.contains(URL_SECRET) && !err.contains("127.0.0.1"),
        "{err}"
    );
}

#[test]
fn redirects_are_not_followed() {
    let (port, rx) = fake_receiver(vec![302, 302, 302]);
    let err = deliver(&delivery_to(port, 1), &quick()).unwrap_err();
    assert_eq!(err, "HTTP 302");
    assert_eq!(rx.iter().take(3).count(), 3);
}
