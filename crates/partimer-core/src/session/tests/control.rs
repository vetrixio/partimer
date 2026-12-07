use chrono::NaiveDate;

use super::*;
use crate::control::{self, ErrorKind, Outcome, RangeArgs, Reply, Request};

fn start_req(project: Option<&str>) -> Request {
    Request::Start {
        project: project.map(str::to_string),
        title: None,
        content: None,
        switch: false,
    }
}

fn run(s: &mut Session<MemFs>, req: Request, now: DateTime<Utc>) -> Reply {
    control::handle(s, &req, now)
}

fn running_entries(s: &Session<MemFs>) -> Vec<Entry> {
    s.data
        .entries
        .iter()
        .filter(|e| e.end.is_none())
        .cloned()
        .collect()
}

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn range(from: NaiveDate, to: NaiveDate) -> RangeArgs {
    RangeArgs {
        from,
        to,
        client: None,
        project: None,
    }
}

// ---- start ----

#[test]
fn start_without_project_is_the_panel_start_button() {
    let mut s = open(seeded(), at(0));
    let r = run(&mut s, start_req(None), at(10));
    assert!(r.ok, "{r:?}");
    assert!(r.changed);
    assert_eq!(r.result, Some(Outcome::Started));
    let e = running_entries(&s).pop().unwrap();
    // Panel selection p1, prefilled with its last title, empty content.
    assert_eq!(e.project_id, "p1");
    assert_eq!((e.title.as_str(), e.content.as_str()), ("首頁切版", ""));
    assert_eq!(disk_entry(&s, &e.id).end, None, "saved like a button press");
    assert_eq!(count_action(&s, "START"), 1);
    assert_eq!(r.entry.unwrap().entry.id, e.id);
    assert_eq!(r.status.unwrap().status, TimerStatus::Running);
}

#[test]
fn start_uses_the_panels_unsaved_text_like_the_tray() {
    let mut s = open(seeded(), at(0));
    s.set_draft("首頁切版".into(), "- 打好的內容".into(), s.draft.generation);
    let r = run(&mut s, start_req(Some("官網改版")), at(10));
    assert_eq!(r.result, Some(Outcome::Started));
    let e = running_entries(&s).pop().unwrap();
    assert_eq!(e.content, "- 打好的內容");
}

#[test]
fn start_other_project_takes_its_last_title_and_keeps_typed_content() {
    let mut s = open(seeded(), at(0));
    s.set_draft("首頁切版".into(), "內容".into(), s.draft.generation);
    run(&mut s, start_req(Some("王小明/設計")), at(10));
    let e = running_entries(&s).pop().unwrap();
    assert_eq!(e.project_id, "p2");
    assert_eq!((e.title.as_str(), e.content.as_str()), ("配色", "內容"));
}

#[test]
fn start_with_title_and_content_overrides_the_fields() {
    let mut s = open(seeded(), at(0));
    let r = run(
        &mut s,
        Request::Start {
            project: Some("p2".into()),
            title: Some("新標題".into()),
            content: Some("- 第一行".into()),
            switch: false,
        },
        at(10),
    );
    assert!(r.ok);
    let e = running_entries(&s).pop().unwrap();
    assert_eq!(
        (e.title.as_str(), e.content.as_str()),
        ("新標題", "- 第一行")
    );
    // The panel shows what was started.
    let p = s.panel_state(at(10));
    assert_eq!(p.draft.title, "新標題");
    assert!(p.draft_saved);
}

#[test]
fn project_lookup_by_id_label_tray_label_and_name() {
    let s = open(seeded(), at(0));
    assert_eq!(s.find_project("p2").unwrap(), "p2");
    assert_eq!(s.find_project("王小明/設計").unwrap(), "p2");
    assert_eq!(s.find_project("王小明・設計").unwrap(), "p2");
    assert_eq!(s.find_project(" 設計 ").unwrap(), "p2");
    assert!(s.find_project("不存在").unwrap_err().contains("找不到專案"));
    assert!(s.find_project("別人/設計").is_err());
}

#[test]
fn ambiguous_project_name_is_refused_and_lists_the_labels() {
    let mut d = base_data();
    d.clients.push(Client {
        extra: Default::default(),
        id: "c2".into(),
        name: "乙公司".into(),
        archived: false,
    });
    d.projects.push(Project {
        extra: Default::default(),
        id: "p3".into(),
        client_id: "c2".into(),
        name: "設計".into(),
        color: 2,
        archived: false,
        pinned: false,
    });
    let mut s = open(seed(&d), at(0));
    let r = run(&mut s, start_req(Some("設計")), at(10));
    assert!(!r.ok);
    assert_eq!(r.error, Some(ErrorKind::Failed));
    assert!(r.message.contains("王小明/設計") && r.message.contains("乙公司/設計"));
    assert!(running_entries(&s).is_empty());
    assert_eq!(s.find_project("乙公司/設計").unwrap(), "p3");
}

#[test]
fn repeated_start_changes_nothing() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(10));
    let before = on_disk(&s);
    let log_before = log_text(&s);
    for req in [start_req(Some("p1")), start_req(None)] {
        let r = run(&mut s, req, at(70));
        assert!(r.ok);
        assert!(!r.changed);
        assert_eq!(r.result, Some(Outcome::AlreadyRunning));
        assert_eq!(r.exit_code(), 0);
        assert!(r.message.contains("沒有變更"));
    }
    assert_eq!(running_entries(&s).len(), 1);
    assert_eq!(on_disk(&s), before);
    assert_eq!(log_text(&s), log_before);
}

#[test]
fn repeated_start_with_text_warns_that_it_was_not_written() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(10));
    let r = run(
        &mut s,
        Request::Start {
            project: Some("p1".into()),
            title: Some("別的".into()),
            content: None,
            switch: false,
        },
        at(20),
    );
    assert_eq!(r.result, Some(Outcome::AlreadyRunning));
    assert_eq!(r.warnings.len(), 1);
    assert_eq!(running_entries(&s)[0].title, "首頁切版");
}

#[test]
fn start_while_timing_another_project_is_a_conflict_without_switch() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(10));
    let before = on_disk(&s);
    let r = run(&mut s, start_req(Some("p2")), at(70));
    assert!(!r.ok);
    assert_eq!(r.error, Some(ErrorKind::Conflict));
    assert_eq!(r.exit_code(), 3);
    assert!(r.message.contains("--switch"), "{}", r.message);
    assert!(!r.changed);
    assert_eq!(on_disk(&s), before);
}

#[test]
fn switch_ends_the_current_entry_with_panel_text_and_starts_the_other() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(0));
    let old = running_id(&s, at(0));
    s.set_draft("首頁切版".into(), "沒存的字".into(), s.draft.generation);
    let r = run(
        &mut s,
        Request::Start {
            project: Some("p2".into()),
            title: None,
            content: None,
            switch: true,
        },
        at(H),
    );
    assert!(r.ok, "{r:?}");
    assert_eq!(r.result, Some(Outcome::Switched));
    let ended = disk_entry(&s, &old);
    assert_eq!(ended.end, Some(at(H)));
    assert_eq!(ended.content, "沒存的字");
    let now = running_entries(&s).pop().unwrap();
    assert_eq!(
        (now.project_id.as_str(), now.title.as_str()),
        ("p2", "配色")
    );
    assert_eq!(count_action(&s, "SWITCH"), 1);
}

#[test]
fn switch_with_text_writes_it_into_the_new_entry() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(0));
    run(
        &mut s,
        Request::Start {
            project: Some("p2".into()),
            title: Some("新的".into()),
            content: Some("c".into()),
            switch: true,
        },
        at(60),
    );
    let now = running_entries(&s).pop().unwrap();
    assert_eq!((now.title.as_str(), now.content.as_str()), ("新的", "c"));
    assert_eq!(disk_entry(&s, &now.id).title, "新的");
}

#[test]
fn archived_project_cannot_be_started() {
    let mut d = base_data();
    d.projects[1].archived = true;
    let mut s = open(seed(&d), at(0));
    let r = run(&mut s, start_req(Some("p2")), at(10));
    assert!(!r.ok);
    assert_eq!(r.error, Some(ErrorKind::Failed));
    assert!(r.message.contains("封存"));
    assert!(running_entries(&s).is_empty());
}

#[test]
fn start_without_any_project_fails_clearly() {
    let mut s = open(MemFs::new(), at(0));
    let r = run(&mut s, start_req(None), at(10));
    assert!(!r.ok);
    assert!(r.message.contains("還沒有任何專案"));
}

#[test]
fn changes_are_refused_while_saving_is_blocked() {
    let fs = MemFs::new();
    fs.put(
        paths().data(),
        br#"{"version":99,"clients":[],"projects":[],"entries":[]}"#,
    );
    let mut s = open(fs, at(0));
    assert!(s.save_blocked());
    let r = run(&mut s, start_req(None), at(10));
    assert!(!r.ok);
    assert_eq!(r.error, Some(ErrorKind::Failed));
    // Reading still works.
    assert!(run(&mut s, Request::Status, at(10)).ok);
}

// ---- stop / pause / resume ----

#[test]
fn stop_when_idle_changes_nothing() {
    let mut s = open(seeded(), at(0));
    let before = on_disk(&s);
    for req in [Request::Stop, Request::Pause, Request::Resume] {
        let r = run(&mut s, req, at(10));
        assert!(r.ok);
        assert!(!r.changed);
        assert_eq!(r.result, Some(Outcome::NotRunning));
        assert_eq!(r.exit_code(), 0);
    }
    assert_eq!(on_disk(&s), before);
    assert_eq!(count_action(&s, "STOP"), 0);
}

#[test]
fn stop_writes_the_panels_unsaved_text_like_the_tray() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(0));
    let id = running_id(&s, at(0));
    s.set_draft("首頁切版".into(), "- 做完了".into(), s.draft.generation);
    let r = run(&mut s, Request::Stop, at(H + 20));
    assert!(r.ok);
    assert!(r.changed);
    assert_eq!(r.result, Some(Outcome::Stopped));
    let e = disk_entry(&s, &id);
    assert_eq!(e.end, Some(at(H + 20)));
    assert_eq!(e.content, "- 做完了");
    let shown = r.entry.unwrap();
    assert_eq!(shown.minutes, Some(60));
    assert_eq!(shown.duration, "1:00:20");
    assert_eq!(count_action(&s, "STOP"), 1);
    assert_eq!(r.status.unwrap().status, TimerStatus::Idle);
    // Stopping again: nothing.
    let again = run(&mut s, Request::Stop, at(H + 30));
    assert_eq!(again.result, Some(Outcome::NotRunning));
    assert_eq!(count_action(&s, "STOP"), 1);
}

#[test]
fn stop_keeps_records_window_text_when_it_conflicts() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(0));
    let id = running_id(&s, at(0));
    s.set_draft("面板".into(), "面板".into(), s.draft.generation);
    let mut form = s.entry_form(&id).unwrap();
    form.title = "紀錄視窗".into();
    s.save_entry(Some(&id), form, at(30)).unwrap();
    run(&mut s, Request::Stop, at(60));
    assert_eq!(disk_entry(&s, &id).title, "紀錄視窗");
}

#[test]
fn pause_and_resume_are_safe_to_repeat() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(0));
    let r = run(&mut s, Request::Resume, at(10));
    assert_eq!(r.result, Some(Outcome::NotPaused));
    assert!(!r.changed);
    let r = run(&mut s, Request::Pause, at(60));
    assert_eq!(r.result, Some(Outcome::Paused));
    assert!(r.changed);
    let r = run(&mut s, Request::Pause, at(70));
    assert_eq!(r.result, Some(Outcome::AlreadyPaused));
    assert!(!r.changed);
    assert_eq!(count_action(&s, "PAUSE"), 1);
    let r = run(&mut s, Request::Resume, at(120));
    assert_eq!(r.result, Some(Outcome::Resumed));
    let st = run(&mut s, Request::Status, at(180)).status.unwrap();
    assert_eq!(st.elapsed_seconds, 120, "the paused minute does not count");
}

#[test]
fn stop_while_paused_ends_at_the_pause() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p1")), at(0));
    let id = running_id(&s, at(0));
    run(&mut s, Request::Pause, at(600));
    run(&mut s, Request::Stop, at(900));
    assert_eq!(disk_entry(&s, &id).end, Some(at(600)));
}

// ---- status ----

#[test]
fn status_matches_the_panel() {
    let mut s = open(seeded(), at(0));
    run(&mut s, start_req(Some("p2")), at(0));
    let st = run(&mut s, Request::Status, at(125)).status.unwrap();
    let p = s.panel_state(at(125));
    assert_eq!(st.status, p.status);
    assert_eq!(st.elapsed_seconds, p.elapsed_seconds);
    assert_eq!(st.elapsed, "0:02:05");
    assert_eq!(st.today.total_seconds, p.today_total_seconds);
    assert_eq!(st.today.count, p.today.len());
    assert_eq!(st.selected_project.unwrap().label, "王小明/設計");
    let r = st.running.unwrap();
    assert_eq!(r.start, "2026-10-06T09:00:00+08:00");
    assert_eq!(r.end, None);
    assert_eq!(r.minutes, None);
}

#[test]
fn idle_status_names_the_project_start_would_use() {
    let mut s = open(seeded(), at(0));
    let r = run(&mut s, Request::Status, at(0));
    assert_eq!(r.message, "沒有在計時");
    let st = r.status.unwrap();
    assert_eq!(st.status, TimerStatus::Idle);
    assert_eq!(st.selected_project.unwrap().id, "p1");
}

// ---- records / stats ----

/// Entries over two months in Asia/Taipei, including one crossing midnight and odd seconds.
fn report_data() -> Data {
    let mut d = base_data();
    d.entries.clear();
    let e = |id: &str, p: &str, start: &str, end: Option<&str>| entry(id, p, start, end, id);
    // 2026-09-30 23:00 → 10-01 00:30 local: belongs to 09-30.
    d.entries.push(e(
        "a",
        "p1",
        "2026-09-30T15:00:00Z",
        Some("2026-09-30T16:30:00Z"),
    ));
    // 10-01 09:00:00 → 09:20:29 (20m 29s → 20 minutes).
    d.entries.push(e(
        "b",
        "p1",
        "2026-10-01T01:00:00Z",
        Some("2026-10-01T01:20:29Z"),
    ));
    // 10-01 10:00:00 → 10:20:30 (→ 21 minutes).
    d.entries.push(e(
        "c",
        "p2",
        "2026-10-01T02:00:00Z",
        Some("2026-10-01T02:20:30Z"),
    ));
    // 10-05 09:00 → 11:00 with 30 paused minutes (→ 90).
    let mut paused = e(
        "d",
        "p2",
        "2026-10-05T01:00:00Z",
        Some("2026-10-05T03:00:00Z"),
    );
    paused.paused_seconds = 1800;
    d.entries.push(paused);
    // Running since 10-06 09:00: listed, never counted.
    d.entries.push(e("r", "p1", T0, None));
    d
}

#[test]
fn month_records_and_stats_equal_the_records_window() {
    let mut s = open(seed(&report_data()), at(0));
    let ui = s.records(
        RecordsQuery {
            year: 2026,
            month: 10,
            client_id: None,
            project_id: None,
        },
        at(600),
    );
    let records = run(
        &mut s,
        Request::Records(range(day(2026, 10, 1), day(2026, 10, 31))),
        at(600),
    )
    .records
    .unwrap();
    assert_eq!(records.total_minutes, ui.total_minutes);
    assert_eq!(records.total_minutes, 20 + 21 + 90);
    assert_eq!(records.total_hm, ui.total_hm);
    assert_eq!(records.total_hours, ui.total_hours);
    let ui_days: Vec<(&str, Vec<&str>)> = ui
        .days
        .iter()
        .map(|d| {
            (
                d.date.as_str(),
                d.entries.iter().map(|e| e.id.as_str()).collect(),
            )
        })
        .collect();
    let cli_days: Vec<(&str, Vec<&str>)> = records
        .days
        .iter()
        .map(|d| {
            (
                d.date.as_str(),
                d.entries.iter().map(|e| e.entry.id.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(cli_days, ui_days, "same days, same order");
    for (cd, ud) in records.days.iter().zip(&ui.days) {
        for (ce, ue) in cd.entries.iter().zip(&ud.entries) {
            assert_eq!(&ce.entry, ue, "each entry exactly as the window shows it");
        }
    }

    let stats = run(
        &mut s,
        Request::Stats(range(day(2026, 10, 1), day(2026, 10, 31))),
        at(600),
    )
    .stats
    .unwrap();
    assert_eq!(stats.total_minutes, ui.total_minutes);
    assert_eq!(stats.per_project, ui.per_project);
    assert_eq!(stats.finished_count, 3);
    assert_eq!(stats.per_client.len(), 1);
    assert_eq!(stats.per_client[0].minutes, ui.total_minutes);
    let per_day: Vec<(&str, i64)> = stats
        .per_day
        .iter()
        .map(|d| (d.date.as_str(), d.minutes))
        .collect();
    assert_eq!(
        per_day,
        [("2026-10-06", 0), ("2026-10-05", 90), ("2026-10-01", 41)]
    );
    assert_eq!(stats.running.unwrap().entry.id, "r");
    assert_eq!(
        stats.today.total_seconds,
        s.panel_state(at(600)).today_total_seconds
    );
}

#[test]
fn ranges_across_months_use_the_same_rounding() {
    let mut s = open(seed(&report_data()), at(0));
    let stats = run(
        &mut s,
        Request::Stats(range(day(2026, 9, 30), day(2026, 10, 1))),
        at(0),
    )
    .stats
    .unwrap();
    // 90 (crosses midnight, counted on its start day) + 20 + 21.
    assert_eq!(stats.total_minutes, 131);
    assert_eq!(stats.total_hm, "2h 11m");
    assert_eq!(stats.total_hours, "2.18");
    let records = run(
        &mut s,
        Request::Records(range(day(2026, 10, 1), day(2026, 10, 1))),
        at(0),
    )
    .records
    .unwrap();
    let ids: Vec<&str> = records.days[0]
        .entries
        .iter()
        .map(|e| e.entry.id.as_str())
        .collect();
    assert_eq!(ids, ["c", "b"], "newest first, as the records window");
    assert_eq!(records.days[0].total_minutes, 41);
    let b = &records.days[0].entries[1];
    assert_eq!(b.minutes, Some(20));
    assert_eq!(b.duration, "0:20:29");
    assert_eq!(b.start, "2026-10-01T09:00:00+08:00");
    assert_eq!(b.end.as_deref(), Some("2026-10-01T09:20:29+08:00"));
}

#[test]
fn records_filter_by_project_or_client_name() {
    let mut s = open(seed(&report_data()), at(0));
    let mut args = range(day(2026, 10, 1), day(2026, 10, 31));
    args.project = Some("設計".into());
    let r = run(&mut s, Request::Stats(args.clone()), at(0))
        .stats
        .unwrap();
    assert_eq!(r.total_minutes, 21 + 90);
    assert_eq!(r.query.project_id.as_deref(), Some("p2"));
    args.project = None;
    args.client = Some("王小明".into());
    let r = run(&mut s, Request::Stats(args.clone()), at(0))
        .stats
        .unwrap();
    assert_eq!(r.total_minutes, 131);
    args.client = Some("沒有這個客戶".into());
    let r = run(&mut s, Request::Stats(args), at(0));
    assert!(!r.ok);
    assert_eq!(r.command, "stats");
    assert!(r.message.contains("找不到客戶"));
}

#[test]
fn reversed_range_is_a_usage_error() {
    let mut s = open(seeded(), at(0));
    let r = run(
        &mut s,
        Request::Records(range(day(2026, 10, 2), day(2026, 10, 1))),
        at(0),
    );
    assert_eq!(r.error, Some(ErrorKind::Usage));
    assert_eq!(r.exit_code(), 2);
}

#[test]
fn projects_hide_archived_unless_asked() {
    let mut d = base_data();
    d.projects[1].archived = true;
    let mut s = open(seed(&d), at(0));
    let r = run(&mut s, Request::Projects { all: false }, at(0));
    let labels: Vec<String> = r.projects.unwrap().into_iter().map(|p| p.label).collect();
    assert_eq!(labels, ["王小明/官網改版"]);
    let all = run(&mut s, Request::Projects { all: true }, at(0))
        .projects
        .unwrap();
    assert_eq!(all.len(), 2);
    assert!(all.iter().any(|p| p.id == "p2" && p.archived));
}

#[test]
fn reading_never_writes() {
    let mut s = open(seed(&report_data()), at(0));
    let files = s.fs.names();
    let data = s.fs.get(&paths().data());
    let log = log_text(&s);
    for req in [
        Request::Status,
        Request::Records(range(day(2026, 9, 1), day(2026, 10, 31))),
        Request::Stats(range(day(2026, 9, 1), day(2026, 10, 31))),
        Request::Projects { all: true },
    ] {
        let r = run(&mut s, req, at(0));
        assert!(r.ok);
        assert!(!r.changed);
    }
    assert_eq!(s.fs.names(), files);
    assert_eq!(s.fs.get(&paths().data()), data);
    assert_eq!(log_text(&s), log);
}

// ---- wire format ----

#[test]
fn requests_and_replies_round_trip_as_json() {
    let req: Request =
        serde_json::from_str(r#"{"command":"start","project":"王小明/設計","switch":true}"#)
            .unwrap();
    assert_eq!(
        req,
        Request::Start {
            project: Some("王小明/設計".into()),
            title: None,
            content: None,
            switch: true
        }
    );
    let req: Request =
        serde_json::from_str(r#"{"command":"stats","from":"2026-10-01","to":"2026-10-31"}"#)
            .unwrap();
    assert!(matches!(req, Request::Stats(_)));

    let mut s = open(seeded(), at(0));
    let reply = run(&mut s, start_req(None), at(10));
    let json = serde_json::to_string(&reply).unwrap();
    assert!(json.contains(r#""result":"started""#), "{json}");
    let back: Reply = serde_json::from_str(&json).unwrap();
    assert_eq!(back, reply);
}

// ---- hour mark (webhook) ----

#[test]
fn hour_mark_counts_worked_hours_like_the_hourly_reminder() {
    let mut s = open(seeded(), at(0));
    assert_eq!(s.hour_mark(at(0)), None, "idle");
    s.start("p1", "", "", at(0)).unwrap();
    let id = running_id(&s, at(0));
    assert_eq!(s.hour_mark(at(H - 1)), None, "under an hour");
    let m = s.hour_mark(at(H)).unwrap();
    assert_eq!(
        (m.entry_id.as_str(), m.hours, m.started_at),
        (id.as_str(), 1, at(0))
    );
    s.pause(at(H + 10)).unwrap();
    assert_eq!(s.hour_mark(at(3 * H)), None, "paused");
    s.resume(at(2 * H)).unwrap();
    // Paused from H+10 to 2H: worked time at 3H is 2H+10s.
    assert_eq!(s.hour_mark(at(3 * H)).unwrap().hours, 2);
    s.stop("", "", at(3 * H)).unwrap();
    assert_eq!(s.hour_mark(at(4 * H)), None);
}

#[test]
fn hourly_reminder_is_unchanged_by_the_shared_hour_count() {
    let mut s = open(seeded(), at(0));
    s.update_settings(|st| st.hourly_reminder = true, at(0));
    s.start("p1", "", "", at(0)).unwrap();
    assert!(s.tick(at(H - 1)).is_empty());
    assert_eq!(
        s.tick(at(H)),
        vec![Reminder::Hourly {
            project_name: "官網改版".into(),
            hours: 1
        }]
    );
    assert!(s.tick(at(H + 1)).is_empty());
    s.pause(at(H + 2)).unwrap();
    assert!(s.tick(at(3 * H)).is_empty(), "no reminder while paused");
}
