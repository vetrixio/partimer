//! End-to-end runs of the command line on temporary folders: direct mode, read-only
//! guarantees, an old app that cannot take commands, and a running app (a real listener with
//! a session behind it, as the Tauri shell sets it up).

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use chrono::Duration as Secs;
use serde_json::Value;

use super::*;
use crate::control::endpoint::Server;
use crate::model::{Client, Data, Entry, Project, parse_data, to_json};
use crate::testutil::{tz, utc};

/// 09:00 on 2026-10-06 in Asia/Taipei.
const T0: &str = "2026-10-06T01:00:00Z";

fn ctx_at(now: DateTime<Utc>) -> Context {
    Context {
        default_dir: None,
        zone: Box::new(|| tz("Asia/Taipei")),
        now: Box::new(move || now),
        legacy_app: Box::new(Vec::new),
        source: crate::control::Source::Cli,
        app_wait: Duration::from_millis(300),
    }
}

fn data() -> Data {
    let mut d = Data::default();
    d.clients.push(Client {
        extra: Default::default(),
        id: "c1".into(),
        name: "王小明".into(),
        archived: false,
    });
    for (id, name) in [("p1", "官網改版"), ("p2", "設計")] {
        d.projects.push(Project {
            extra: Default::default(),
            id: id.into(),
            client_id: "c1".into(),
            name: name.into(),
            color: 0,
            archived: false,
            pinned: false,
        });
    }
    d.entries.push(Entry {
        extra: Default::default(),
        id: "e1".into(),
        project_id: "p1".into(),
        start: utc("2026-10-05T01:00:00Z"),
        end: Some(utc("2026-10-05T02:30:00Z")),
        title: "首頁切版".into(),
        content: String::new(),
        paused_seconds: 0,
        pause_started_at: None,
    });
    d.settings.last_project_id = Some("p1".into());
    d
}

fn seeded_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("data.json"), to_json(&data())).unwrap();
    dir
}

fn args(dir: &Path, words: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = words.iter().map(|s| s.to_string()).collect();
    v.push("--data-dir".into());
    v.push(dir.display().to_string());
    v
}

/// (exit code, stdout, stderr)
fn cli(ctx: &Context, a: Vec<String>) -> (i32, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(a, ctx, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn cli_json(ctx: &Context, dir: &Path, words: &[&str]) -> (i32, Value) {
    let mut w = words.to_vec();
    w.push("--json");
    let (code, out, _) = cli(ctx, args(dir, &w));
    (code, serde_json::from_str(&out).expect("JSON on stdout"))
}

fn on_disk(dir: &Path) -> Data {
    parse_data(&std::fs::read(dir.join("data.json")).unwrap()).unwrap()
}

/// Every file under `dir` with its bytes.
fn snapshot(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.clone(), std::fs::read(&p).unwrap()));
            }
        }
    }
    out.sort();
    out
}

// ---- parsing ----

#[test]
fn cli_commands_are_recognised_and_app_arguments_are_not() {
    for a in [
        "status",
        "start",
        "stop",
        "records",
        "stats",
        "projects",
        "help",
        "--version",
    ] {
        assert!(is_cli_command(a), "{a}");
    }
    for a in ["", "--autostart", "-psn_0_123", "open"] {
        assert!(!is_cli_command(a), "{a}");
    }
}

#[test]
fn usage_errors_exit_2_with_a_clear_message() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    for words in [
        vec!["frobnicate"],
        vec!["status", "--nope"],
        vec!["stop", "extra"],
        vec!["records", "--from", "2026/10/01"],
        vec!["records", "--today", "--week"],
        vec!["stats", "--to", "2026-10-01"],
        vec!["stats", "--month", "2026-13"],
        vec!["records", "--from", "2026-10-05", "--to", "2026-10-01"],
        vec!["start", "p1", "--project", "p2"],
        vec!["start", "--title"],
    ] {
        let (code, out, err) = cli(&ctx, args(dir.path(), &words));
        assert_eq!(code, 2, "{words:?}");
        assert!(out.is_empty());
        assert!(err.starts_with("錯誤："), "{words:?}: {err}");
        let (code, json) = cli_json(&ctx, dir.path(), &words);
        assert_eq!(code, 2);
        assert_eq!(json["ok"], false);
        assert_eq!(json["error"], "usage");
    }
}

#[test]
fn date_ranges_resolve_in_local_time() {
    let dir = seeded_dir();
    // Wednesday 2026-10-07 07:30 in Taipei (still 10-06 in UTC).
    let ctx = ctx_at(utc("2026-10-06T23:30:00Z"));
    let span = |words: &[&str]| {
        let (code, json) = cli_json(&ctx, dir.path(), words);
        assert_eq!(code, 0, "{words:?}: {json}");
        let q = &json["records"]["query"];
        (
            q["from"].as_str().unwrap().to_string(),
            q["to"].as_str().unwrap().to_string(),
        )
    };
    let s = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(span(&["records"]), s("2026-10-01", "2026-10-31"));
    assert_eq!(span(&["records", "--today"]), s("2026-10-07", "2026-10-07"));
    assert_eq!(
        span(&["records", "--yesterday"]),
        s("2026-10-06", "2026-10-06")
    );
    assert_eq!(span(&["records", "--week"]), s("2026-10-05", "2026-10-11"));
    assert_eq!(
        span(&["records", "--last-week"]),
        s("2026-09-28", "2026-10-04")
    );
    assert_eq!(
        span(&["records", "--month", "2026-02"]),
        s("2026-02-01", "2026-02-28")
    );
    assert_eq!(
        span(&["records", "--date=2026-09-30"]),
        s("2026-09-30", "2026-09-30")
    );
    assert_eq!(
        span(&["records", "--from", "2026-09-15"]),
        s("2026-09-15", "2026-10-07")
    );
    assert_eq!(
        span(&["records", "--from", "2026-09-15", "--to", "2026-09-20"]),
        s("2026-09-15", "2026-09-20")
    );
}

// ---- direct mode (app not running) ----

#[test]
fn direct_start_status_stop_cycle() {
    let dir = seeded_dir();
    let t0 = utc(T0);
    let (code, json) = cli_json(
        &ctx_at(t0),
        dir.path(),
        &["start", "設計", "-t", "配色二稿"],
    );
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["mode"], "direct");
    assert_eq!(json["result"], "started");
    assert_eq!(json["changed"], true);
    let running: Vec<Entry> = on_disk(dir.path())
        .entries
        .into_iter()
        .filter(|e| e.end.is_none())
        .collect();
    assert_eq!(running.len(), 1);
    assert_eq!(
        (running[0].project_id.as_str(), running[0].title.as_str()),
        ("p2", "配色二稿")
    );
    // The app's own bookkeeping happened: daily backup and activity log.
    assert!(dir.path().join("backups/data-2026-10-06.json").exists());
    let log = std::fs::read_to_string(dir.path().join("activity.log")).unwrap();
    assert!(log.contains("\tSTART\t"), "{log}");
    // The lock is released afterwards.
    assert!(!endpoint::is_locked(dir.path()));

    let later = t0 + Secs::seconds(3725);
    let (code, out, err) = cli(&ctx_at(later), args(dir.path(), &["status"]));
    assert_eq!(code, 0);
    assert!(err.is_empty(), "{err}");
    assert!(
        out.starts_with("計時中：王小明/設計（已計時 1:02:05）"),
        "{out}"
    );
    assert!(out.contains("來源：資料檔（app 沒有在執行）"));

    let (code, out, _) = cli(&ctx_at(later), args(dir.path(), &["stop"]));
    assert_eq!(code, 0);
    assert!(
        out.starts_with("已停止計時：王小明/設計，這筆 1:02:05"),
        "{out}"
    );
    let e = on_disk(dir.path())
        .entries
        .into_iter()
        .find(|e| e.project_id == "p2")
        .unwrap();
    assert_eq!(e.end, Some(later));

    let (code, json) = cli_json(&ctx_at(later), dir.path(), &["stop"]);
    assert_eq!(code, 0);
    assert_eq!(json["result"], "notRunning");
    assert_eq!(json["changed"], false);
}

#[test]
fn direct_conflict_and_switch() {
    let dir = seeded_dir();
    let t0 = utc(T0);
    cli(&ctx_at(t0), args(dir.path(), &["start", "p1"]));
    let before = std::fs::read(dir.path().join("data.json")).unwrap();
    let (code, json) = cli_json(&ctx_at(t0), dir.path(), &["start", "p2"]);
    assert_eq!(code, 3);
    assert_eq!(json["error"], "conflict");
    assert_eq!(std::fs::read(dir.path().join("data.json")).unwrap(), before);
    let (code, json) = cli_json(
        &ctx_at(t0 + Secs::seconds(60)),
        dir.path(),
        &["start", "p2", "--switch"],
    );
    assert_eq!(code, 0);
    assert_eq!(json["result"], "switched");
}

#[test]
fn direct_save_failure_is_reported_as_failure() {
    let dir = seeded_dir();
    // A directory where data.json.tmp should go makes the save fail.
    std::fs::create_dir(dir.path().join("data.json.tmp")).unwrap();
    let (code, json) = cli_json(&ctx_at(utc(T0)), dir.path(), &["start"]);
    assert_eq!(code, 1, "{json}");
    assert_eq!(json["ok"], false);
    assert!(json["message"].as_str().unwrap().contains("存檔失敗"));
    assert!(on_disk(dir.path()).entries.iter().all(|e| e.end.is_some()));
}

#[test]
fn reading_writes_nothing_at_all() {
    let dir = seeded_dir();
    let before = snapshot(dir.path());
    let ctx = ctx_at(utc(T0));
    for words in [
        &["status"][..],
        &["records", "--month", "2026-10"],
        &["stats", "--week"],
        &["projects", "--all"],
    ] {
        let (code, _, _) = cli(&ctx, args(dir.path(), words));
        assert_eq!(code, 0, "{words:?}");
        let (code, _) = cli_json(&ctx, dir.path(), words);
        assert_eq!(code, 0);
    }
    assert_eq!(
        snapshot(dir.path()),
        before,
        "no backup, no log, no lock file"
    );
}

#[test]
fn reading_a_missing_folder_does_not_create_it() {
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("nothing-here");
    let (code, json) = cli_json(&ctx_at(utc(T0)), &dir, &["status"]);
    assert_eq!(code, 0);
    assert_eq!(json["status"]["status"], "idle");
    assert!(
        json["warnings"][0]
            .as_str()
            .unwrap()
            .contains("沒有 data.json")
    );
    assert!(!dir.exists());
}

// ---- an app without command-line control is running ----

fn legacy_ctx(dir: &Path) -> Context {
    Context {
        default_dir: Some(dir.to_path_buf()),
        legacy_app: Box::new(|| vec![4242]),
        ..ctx_at(utc(T0))
    }
}

#[test]
fn old_app_running_refuses_changes_and_allows_reading() {
    let dir = seeded_dir();
    let before = snapshot(dir.path());
    let ctx = legacy_ctx(dir.path());
    for words in [&["start"][..], &["stop"], &["pause"], &["resume"]] {
        let (code, out, err) = cli(&ctx, args(dir.path(), words));
        assert_eq!(code, 4, "{words:?}");
        assert!(out.is_empty());
        assert!(err.contains("舊版本") && err.contains("沒有變更"), "{err}");
    }
    let (code, json) = cli_json(&ctx, dir.path(), &["status"]);
    assert_eq!(code, 0);
    assert_eq!(json["mode"], "readOnly");
    assert!(json["warnings"][0].as_str().unwrap().contains("舊版本"));
    assert_eq!(snapshot(dir.path()), before);
}

#[test]
fn old_app_only_matters_for_the_default_folder() {
    let dir = seeded_dir();
    let other = tempfile::tempdir().unwrap();
    let ctx = legacy_ctx(other.path());
    let (code, json) = cli_json(&ctx, dir.path(), &["start"]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["mode"], "direct");
}

// ---- the app is running ----

/// What the Tauri shell does: hold the lock, open the session, answer on the listener.
struct FakeApp {
    _lock: InstanceLock,
    server: Server,
    session: Arc<Mutex<Session<RealFs>>>,
    broadcasts: Arc<AtomicUsize>,
}

fn start_app(dir: &Path, now: DateTime<Utc>) -> FakeApp {
    let lock = InstanceLock::try_acquire(dir)
        .unwrap()
        .expect("lock is free");
    let session = Arc::new(Mutex::new(Session::open(
        RealFs,
        Paths {
            dir: dir.to_path_buf(),
        },
        tz("Asia/Taipei"),
        now,
    )));
    let broadcasts = Arc::new(AtomicUsize::new(0));
    let (s, b) = (session.clone(), broadcasts.clone());
    let server = Server::start(dir, move |req, _source| {
        let reply = handle(&mut s.lock().unwrap(), &req, now);
        if reply.changed {
            b.fetch_add(1, Ordering::SeqCst);
        }
        reply
    })
    .unwrap();
    FakeApp {
        _lock: lock,
        server,
        session,
        broadcasts,
    }
}

#[test]
fn running_app_answers_and_its_panel_sees_the_change() {
    let dir = seeded_dir();
    let t0 = utc(T0);
    let app = start_app(dir.path(), t0);
    // Text typed in the panel but not saved.
    {
        let mut s = app.session.lock().unwrap();
        let generation = s.panel_state(t0).draft.generation;
        s.set_draft("首頁切版".into(), "- 面板上打的".into(), generation);
    }
    let ctx = ctx_at(t0);
    let (code, json) = cli_json(&ctx, dir.path(), &["start"]);
    assert_eq!(code, 0, "{json}");
    assert_eq!(json["mode"], "app");
    assert_eq!(json["appVersion"], VERSION);
    assert_eq!(json["result"], "started");
    assert_eq!(app.broadcasts.load(Ordering::SeqCst), 1);
    let panel = app.session.lock().unwrap().panel_state(t0);
    assert_eq!(panel.status, TimerStatus::Running);
    assert_eq!(panel.running.unwrap().content, "- 面板上打的");
    // The app saved it.
    assert!(on_disk(dir.path()).entries.iter().any(|e| e.end.is_none()));

    let (code, json) = cli_json(&ctx, dir.path(), &["start"]);
    assert_eq!(code, 0);
    assert_eq!(json["result"], "alreadyRunning");
    assert_eq!(
        app.broadcasts.load(Ordering::SeqCst),
        1,
        "no-op is not broadcast"
    );

    let (code, out, _) = cli(&ctx, args(dir.path(), &["status"]));
    assert_eq!(code, 0);
    assert!(
        out.contains(&format!("來源：執行中的 app（{VERSION}）")),
        "{out}"
    );

    let (code, json) = cli_json(&ctx, dir.path(), &["stop"]);
    assert_eq!(code, 0);
    assert_eq!(json["result"], "stopped");
    assert_eq!(
        app.session.lock().unwrap().panel_state(t0).status,
        TimerStatus::Idle
    );
    app.server.remove_endpoint();
    assert!(!dir.path().join("control.json").exists());
}

#[test]
fn while_the_app_runs_the_command_line_never_writes_data_json_itself() {
    let dir = seeded_dir();
    let t0 = utc(T0);
    let app = start_app(dir.path(), t0);
    // The app's in-memory state differs from the file: anything that loaded and saved the
    // file itself would lose this project.
    app.session
        .lock()
        .unwrap()
        .add_project("乙公司", "新案子", "", "", t0)
        .unwrap();
    let (code, json) = cli_json(&ctx_at(t0), dir.path(), &["start", "乙公司/新案子"]);
    assert_eq!(code, 0, "{json}");
    let d = on_disk(dir.path());
    assert!(d.projects.iter().any(|p| p.name == "新案子"));
    assert!(d.entries.iter().any(|e| e.end.is_none()));
}

#[test]
fn locked_folder_without_a_listener_is_unavailable_not_written() {
    let dir = seeded_dir();
    let _lock = InstanceLock::try_acquire(dir.path()).unwrap().unwrap();
    let before = std::fs::read(dir.path().join("data.json")).unwrap();
    let (code, json) = cli_json(&ctx_at(utc(T0)), dir.path(), &["start"]);
    assert_eq!(code, 4, "{json}");
    assert_eq!(json["error"], "unavailable");
    assert_eq!(std::fs::read(dir.path().join("data.json")).unwrap(), before);
}

#[test]
fn a_stale_endpoint_file_is_not_trusted() {
    let dir = seeded_dir();
    let app = start_app(dir.path(), utc(T0));
    // Someone else's token: the app refuses it and does nothing.
    let mut ep = endpoint::read_endpoint(dir.path()).unwrap();
    ep.token = "wrong".into();
    std::fs::write(
        dir.path().join("control.json"),
        serde_json::to_vec(&ep).unwrap(),
    )
    .unwrap();
    let (code, json) = cli_json(&ctx_at(utc(T0)), dir.path(), &["start"]);
    assert_eq!(code, 4, "{json}");
    assert_eq!(app.broadcasts.load(Ordering::SeqCst), 0);
    assert!(on_disk(dir.path()).entries.iter().all(|e| e.end.is_some()));
}

#[cfg(unix)]
#[test]
fn endpoint_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = seeded_dir();
    let _app = start_app(dir.path(), utc(T0));
    let mode = std::fs::metadata(dir.path().join("control.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn the_app_waits_for_a_command_line_holding_the_lock() {
    let dir = seeded_dir();
    let held = InstanceLock::try_acquire(dir.path()).unwrap().unwrap();
    assert!(InstanceLock::try_acquire(dir.path()).unwrap().is_none());
    let path = dir.path().to_path_buf();
    let waiter = std::thread::spawn(move || {
        InstanceLock::acquire_waiting(&path, Duration::from_secs(5))
            .unwrap()
            .is_some()
    });
    std::thread::sleep(Duration::from_millis(200));
    drop(held);
    assert!(waiter.join().unwrap());
}
