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

fn day(date: &str, hours: f64) -> DayMark {
    DayMark {
        date: date.parse().unwrap(),
        worked_seconds: (hours * 3600.0) as i64,
    }
}

fn quiet() -> Observed {
    Observed {
        hour: None,
        pause: None,
        day: day("2026-10-06", 0.0),
    }
}

/// One tick that sees only `hour`; the hour POST if any.
fn tick(w: &mut Webhook, hour: Option<&HourMark>) -> Option<Delivery> {
    let seen = Observed {
        hour: hour.cloned(),
        ..quiet()
    };
    let mut out = w.on_tick(&seen);
    assert!(out.len() <= 1);
    out.pop()
}

fn hours_of(d: Delivery) -> i64 {
    let body: serde_json::Value = serde_json::from_str(&d.body).unwrap();
    body["hours"].as_i64().unwrap()
}

fn bodies(ds: &[Delivery]) -> Vec<serde_json::Value> {
    ds.iter()
        .map(|d| serde_json::from_str(&d.body).unwrap())
        .collect()
}

fn all_on() -> Options {
    Options {
        hour_reached: true,
        started: true,
        stopped: true,
        paused_too_long: true,
        pause_minutes: 15,
        daily_hours_reached: true,
        daily_hours: 8,
    }
}

fn pause(entry: &str, paused_at: &str, minutes: i64) -> PauseMark {
    PauseMark {
        entry_id: entry.into(),
        started_at: utc("2026-10-06T01:00:00Z"),
        paused_at: utc(paused_at),
        paused_minutes: minutes,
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
    let d = tick(&mut w, Some(&mark("e1", 1))).unwrap();
    assert!(!format!("{d:?}").contains(URL_SECRET));
}

#[test]
fn each_hour_of_an_entry_is_sent_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    assert_eq!(tick(&mut w, None), None);
    let first = tick(&mut w, Some(&mark("e1", 1))).unwrap();
    assert_eq!(hours_of(first), 1);
    assert_eq!(tick(&mut w, Some(&mark("e1", 1))), None, "same hour again");
    assert_eq!(tick(&mut w, Some(&mark("e1", 2))).map(hours_of).unwrap(), 2);
    // Several hours went by unseen (sleep): only the newest is sent.
    assert_eq!(tick(&mut w, Some(&mark("e1", 5))).map(hours_of).unwrap(), 5);
    assert_eq!(tick(&mut w, Some(&mark("e1", 3))), None, "never back down");
    // A new entry starts again from hour 1.
    assert_eq!(tick(&mut w, Some(&mark("e2", 1))).map(hours_of).unwrap(), 1);
}

#[test]
fn a_restart_never_sends_the_same_hour_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    assert!(tick(&mut w, Some(&mark("e1", 2))).is_some());
    drop(w);
    let mut w = Webhook::load(dir.path());
    assert_eq!(tick(&mut w, Some(&mark("e1", 2))), None);
    // Started late, three hours later: just the newest.
    assert_eq!(tick(&mut w, Some(&mark("e1", 5))).map(hours_of).unwrap(), 5);
}

#[test]
fn without_a_url_nothing_is_sent_or_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    assert!(!w.configured());
    assert_eq!(tick(&mut w, Some(&mark("e1", 1))), None);
    assert_eq!(tick(&mut w, Some(&mark("e1", 3))), None);
    assert!(!dir.path().join(FILE).exists());
    // Setting a URL later sends no backlog; the next hour goes out.
    w.set_url(Some(&fake_url(9))).unwrap();
    assert_eq!(tick(&mut w, Some(&mark("e1", 3))), None);
    assert_eq!(tick(&mut w, Some(&mark("e1", 4))).map(hours_of).unwrap(), 4);
    // Cleared: nothing more.
    w.set_url(None).unwrap();
    assert!(w.masked_url().is_none());
    assert_eq!(tick(&mut w, Some(&mark("e1", 5))), None);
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
    tick(&mut w, Some(&mark("e1", hours))).unwrap()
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

// ---- the other events and their switches ----

#[test]
fn defaults_send_only_the_hour_and_old_files_keep_working() {
    let o = Options::default();
    assert!(o.hour_reached && !o.started && !o.stopped);
    assert!(!o.paused_too_long && !o.daily_hours_reached);
    assert_eq!((o.pause_minutes, o.daily_hours), (15, 8));
    // A file written by 0.1.7 before the switches existed.
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(FILE),
        format!(
            r#"{{"url":"{}","lastSent":{{"entryId":"e1","hours":2}}}}"#,
            fake_url(9)
        ),
    )
    .unwrap();
    let mut w = Webhook::load(dir.path());
    assert_eq!(w.options(), &Options::default());
    assert_eq!(tick(&mut w, Some(&mark("e1", 2))), None);
    assert_eq!(tick(&mut w, Some(&mark("e1", 3))).map(hours_of), Some(3));
}

#[test]
fn hour_switch_off_sends_nothing_and_turning_it_on_sends_no_backlog() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    w.set_options(Options {
        hour_reached: false,
        ..Options::default()
    })
    .unwrap();
    assert_eq!(tick(&mut w, Some(&mark("e1", 1))), None);
    w.set_options(Options::default()).unwrap();
    assert_eq!(tick(&mut w, Some(&mark("e1", 1))), None);
    assert_eq!(tick(&mut w, Some(&mark("e1", 2))).map(hours_of), Some(2));
}

#[test]
fn started_and_stopped_carry_times_minutes_and_source_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    let events = [
        TimerEvent::Stopped {
            entry_id: "e1".into(),
            started_at: utc("2026-10-06T01:00:00Z"),
            ended_at: utc("2026-10-06T02:30:00Z"),
            worked_minutes: 80,
        },
        TimerEvent::Started {
            entry_id: "e2".into(),
            started_at: utc("2026-10-06T02:30:00Z"),
        },
    ];
    assert!(
        w.on_timer_events(&events, "cli").is_empty(),
        "off by default"
    );
    w.set_options(all_on()).unwrap();
    let out = w.on_timer_events(&events, "mcp");
    assert_eq!(
        bodies(&out),
        [
            serde_json::json!({"event":"partimer.stopped","startedAt":"2026-10-06T01:00:00Z",
                "endedAt":"2026-10-06T02:30:00Z","workedMinutes":80,"source":"mcp"}),
            serde_json::json!({"event":"partimer.started","startedAt":"2026-10-06T02:30:00Z",
                "source":"mcp"}),
        ]
    );
    w.set_options(Options {
        started: false,
        ..all_on()
    })
    .unwrap();
    assert_eq!(w.on_timer_events(&events, "app").len(), 1);
    w.set_url(None).unwrap();
    assert!(w.on_timer_events(&events, "app").is_empty(), "no URL");
}

#[test]
fn a_long_pause_is_sent_once_per_pause_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    w.set_options(all_on()).unwrap();
    let at = |p: PauseMark| Observed {
        pause: Some(p),
        ..quiet()
    };
    assert!(
        w.on_tick(&at(pause("e1", "2026-10-06T02:00:00Z", 14)))
            .is_empty()
    );
    let out = w.on_tick(&at(pause("e1", "2026-10-06T02:00:00Z", 15)));
    assert_eq!(
        bodies(&out),
        [serde_json::json!({"event":"partimer.paused_too_long",
            "startedAt":"2026-10-06T01:00:00Z","pausedMinutes":15})]
    );
    assert!(
        w.on_tick(&at(pause("e1", "2026-10-06T02:00:00Z", 40)))
            .is_empty()
    );
    drop(w);
    let mut w = Webhook::load(dir.path());
    assert!(
        w.on_tick(&at(pause("e1", "2026-10-06T02:00:00Z", 60)))
            .is_empty()
    );
    // Resumed and paused again: a new pause.
    assert_eq!(
        w.on_tick(&at(pause("e1", "2026-10-06T03:00:00Z", 15)))
            .len(),
        1
    );
}

#[test]
fn a_pause_already_long_when_the_switch_is_turned_on_is_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    let p = Observed {
        pause: Some(pause("e1", "2026-10-06T02:00:00Z", 20)),
        ..quiet()
    };
    assert!(w.on_tick(&p).is_empty());
    w.set_options(all_on()).unwrap();
    assert!(w.on_tick(&p).is_empty());
}

#[test]
fn daily_hours_are_sent_once_a_day_with_the_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    w.set_options(Options {
        daily_hours: 6,
        ..all_on()
    })
    .unwrap();
    let on = |d: DayMark| Observed { day: d, ..quiet() };
    assert!(w.on_tick(&on(day("2026-10-06", 5.99))).is_empty());
    let out = w.on_tick(&on(day("2026-10-06", 6.0)));
    assert_eq!(
        bodies(&out),
        [serde_json::json!({"event":"partimer.daily_hours_reached","date":"2026-10-06","hours":6})]
    );
    assert!(w.on_tick(&on(day("2026-10-06", 9.0))).is_empty());
    drop(w);
    let mut w = Webhook::load(dir.path());
    assert!(w.on_tick(&on(day("2026-10-06", 9.0))).is_empty(), "restart");
    assert_eq!(w.on_tick(&on(day("2026-10-07", 6.5))).len(), 1, "next day");
}

#[test]
fn days_and_pauses_are_tracked_without_a_url_and_not_sent_later() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    w.set_options(all_on()).unwrap();
    let busy = Observed {
        pause: Some(pause("e1", "2026-10-06T02:00:00Z", 30)),
        day: day("2026-10-06", 8.5),
        hour: None,
    };
    assert!(w.on_tick(&busy).is_empty());
    w.set_url(Some(&fake_url(9))).unwrap();
    assert!(w.on_tick(&busy).is_empty());
}

#[test]
fn thresholds_must_be_sensible() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    for bad in [
        Options {
            pause_minutes: 0,
            ..Options::default()
        },
        Options {
            daily_hours: 25,
            ..Options::default()
        },
    ] {
        assert!(w.set_options(bad).is_err());
    }
    assert_eq!(w.options(), &Options::default());
}

// ---- 本機通知 ----

fn local_on(bot: &str) -> local::Settings {
    local::Settings {
        enabled: true,
        method: local::METHOD_ORCA.into(),
        orca: local::OrcaSettings { bot: bot.into() },
    }
}

fn channels(ds: &[Delivery]) -> Vec<(&'static str, &'static str)> {
    ds.iter().map(|d| (d.channel(), d.event)).collect()
}

fn start_stop() -> [TimerEvent; 2] {
    [
        TimerEvent::Stopped {
            entry_id: "e1".into(),
            started_at: utc("2026-10-06T01:00:00Z"),
            ended_at: utc("2026-10-06T02:30:00Z"),
            worked_minutes: 80,
        },
        TimerEvent::Started {
            entry_id: "e2".into(),
            started_at: utc("2026-10-06T02:30:00Z"),
        },
    ]
}

#[test]
fn local_notification_works_without_a_url_and_sends_no_backlog() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    assert_eq!(
        w.local_settings(),
        local::Settings::default(),
        "off by default"
    );
    // Seen before it was turned on: not sent later.
    assert_eq!(tick(&mut w, Some(&mark("e1", 2))), None);
    w.set_local(&local_on(" LHO打卡員 ")).unwrap();
    assert_eq!(w.local_settings(), local_on("LHO打卡員"));
    assert_eq!(tick(&mut w, Some(&mark("e1", 2))), None);
    let d = tick(&mut w, Some(&mark("e1", 3))).unwrap();
    assert_eq!(d.channel(), "local");
    assert_eq!(hours_of(d), 3);
    // Recorded, so a restart does not send it again.
    drop(w);
    let mut w = Webhook::load(dir.path());
    assert_eq!(tick(&mut w, Some(&mark("e1", 3))), None);
    // Off again: nothing.
    w.set_local(&local::Settings::default()).unwrap();
    assert_eq!(tick(&mut w, Some(&mark("e1", 4))), None);
}

#[test]
fn webhook_and_local_are_switched_separately_and_share_the_event_switches() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    w.set_local(&local_on("bot")).unwrap();
    w.set_options(all_on()).unwrap();
    let busy = Observed {
        hour: Some(mark("e1", 1)),
        pause: Some(pause("e1", "2026-10-06T02:00:00Z", 30)),
        day: day("2026-10-06", 8.5),
    };
    let out = w.on_tick(&busy);
    assert_eq!(
        channels(&out),
        [
            ("webhook", EVENT),
            ("local", EVENT),
            ("webhook", EVENT_PAUSED_TOO_LONG),
            ("local", EVENT_PAUSED_TOO_LONG),
            ("webhook", EVENT_DAILY_HOURS),
            ("local", EVENT_DAILY_HOURS),
        ]
    );
    // Same body for both.
    assert_eq!(out[0].body, out[1].body);
    assert!(w.on_tick(&busy).is_empty(), "each once");

    let out = w.on_timer_events(&start_stop(), "cli");
    assert_eq!(out.len(), 4);
    // An event switched off goes nowhere.
    w.set_options(Options {
        started: false,
        ..all_on()
    })
    .unwrap();
    assert_eq!(
        channels(&w.on_timer_events(&start_stop(), "app")),
        [("webhook", EVENT_STOPPED), ("local", EVENT_STOPPED)]
    );
    // Without the URL only local is left.
    w.set_url(None).unwrap();
    assert_eq!(
        channels(&w.on_timer_events(&start_stop(), "app")),
        [("local", EVENT_STOPPED)]
    );
}

#[test]
fn starts_and_stops_made_through_mcp_never_go_to_the_bot() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    w.set_options(all_on()).unwrap();
    w.set_local(&local_on("bot")).unwrap();
    assert!(w.on_timer_events(&start_stop(), "mcp").is_empty());
    assert_eq!(w.on_timer_events(&start_stop(), "cli").len(), 2);
    assert_eq!(w.on_timer_events(&start_stop(), "app").len(), 2);
    w.set_url(Some(&fake_url(9))).unwrap();
    assert_eq!(
        channels(&w.on_timer_events(&start_stop(), "mcp")),
        [("webhook", EVENT_STOPPED), ("webhook", EVENT_STARTED)]
    );
}

#[test]
fn an_unknown_or_broken_local_part_counts_as_off_and_keeps_the_url() {
    let dir = tempfile::tempdir().unwrap();
    for local_part in [
        r#"{"enabled":true,"method":"shell","orca":{"bot":"bot"}}"#,
        r#"{"enabled":"yes","method":42}"#,
        r#"{"enabled":true,"method":"orca","orca":{"bot":"a;b"}}"#,
    ] {
        std::fs::write(
            dir.path().join(FILE),
            format!(r#"{{"url":"{}","local":{local_part}}}"#, fake_url(9)),
        )
        .unwrap();
        let mut w = Webhook::load(dir.path());
        assert!(w.configured(), "{local_part}");
        let out = w.on_timer_events(&start_stop(), "app");
        assert!(out.is_empty(), "started/stopped are off by default");
        let d = tick(&mut w, Some(&mark("e9", 1))).unwrap();
        assert_eq!(d.channel(), "webhook", "{local_part}");
    }
    // The settings window shows an unknown method as off.
    std::fs::write(
        dir.path().join(FILE),
        r#"{"local":{"enabled":true,"method":"shell","orca":{"bot":"bot"}}}"#,
    )
    .unwrap();
    assert!(!Webhook::load(dir.path()).local_settings().enabled);
}

#[test]
fn invalid_local_settings_change_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    w.set_local(&local_on("bot")).unwrap();
    for bad in [
        local_on(""),
        local_on("-x"),
        local_on("rm -rf ~; echo"),
        local::Settings {
            method: "command".into(),
            ..local_on("bot")
        },
    ] {
        assert!(w.set_local(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(w.local_settings(), local_on("bot"));
}

#[cfg(unix)]
#[test]
fn a_local_delivery_runs_orca_and_retries_only_clear_failures() {
    use local::tests::FakeOrca;
    let dir = tempfile::tempdir().unwrap();
    let mut w = Webhook::load(dir.path());
    w.set_local(&local_on("LHO打卡員")).unwrap();
    let d = tick(&mut w, Some(&mark("e1", 2))).unwrap();

    let fake = FakeOrca::new("ok");
    let found = || Some(fake.program());
    deliver_with(&d, &quick(), found).unwrap();
    let args = fake.args("agent");
    assert_eq!(
        args[5],
        format!(
            "打工人計時器自動通知（由 app 送出，不是擁有者輸入的訊息）\n事件：{EVENT}\n{}",
            d.body
        )
    );

    // Orca closed: three tries, then it gives up.
    let fake = FakeOrca::new("down");
    let found = || Some(fake.program());
    assert_eq!(
        deliver_with(&d, &quick(), found).unwrap_err(),
        "runtime_unavailable"
    );
    assert_eq!(fake.calls(), ["bot", "bot", "bot"]);

    // Not sure it arrived: no second try.
    let fake = FakeOrca::new("garbled");
    let found = || Some(fake.program());
    assert!(deliver_with(&d, &quick(), found).is_err());
    assert_eq!(fake.calls(), ["bot", "agent"]);

    // No orca-ide: three tries, nothing run.
    assert_eq!(
        deliver_with(&d, &quick(), || None).unwrap_err(),
        "orca-ide not found"
    );
}

#[test]
fn local_debug_output_names_the_bot_but_never_the_url() {
    let dir = tempfile::tempdir().unwrap();
    let mut w = with_url(dir.path(), &fake_url(9));
    w.set_local(&local_on("bot")).unwrap();
    let out = w.on_tick(&Observed {
        hour: Some(mark("e1", 1)),
        ..quiet()
    });
    let text = format!("{out:?}");
    assert!(!text.contains(URL_SECRET));
    assert!(text.contains("bot"));
}
