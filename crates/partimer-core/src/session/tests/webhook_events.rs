//! What the session tells the webhook: starts, stops, pauses and today's total.

use super::*;
use crate::control::{self, Request};
use crate::webhook::TimerEvent;

fn kinds(events: &[TimerEvent]) -> Vec<(&'static str, &str)> {
    events
        .iter()
        .map(|e| match e {
            TimerEvent::Started { entry_id, .. } => ("started", entry_id.as_str()),
            TimerEvent::Stopped { entry_id, .. } => ("stopped", entry_id.as_str()),
        })
        .collect()
}

#[test]
fn start_and_stop_are_reported_once_with_times_and_minutes() {
    let mut s = open(seeded(), at(0));
    assert!(s.take_timer_events().is_empty());
    s.start("p1", "A", "", at(0)).unwrap();
    let id = running_id(&s, at(0));
    assert_eq!(
        s.take_timer_events(),
        [TimerEvent::Started {
            entry_id: id.clone(),
            started_at: at(0),
        }]
    );
    assert!(s.take_timer_events().is_empty(), "taken");
    s.pause(at(600)).unwrap();
    s.resume(at(1200)).unwrap();
    s.save_draft("B", "x", at(1300)).unwrap();
    assert!(
        s.take_timer_events().is_empty(),
        "pause, resume, save: no start or stop"
    );
    s.stop("B", "x", at(3600 + 30)).unwrap();
    assert_eq!(
        s.take_timer_events(),
        [TimerEvent::Stopped {
            entry_id: id,
            started_at: at(0),
            ended_at: at(3630),
            // 60.5 min minus the 10 min pause, rounded like the records window.
            worked_minutes: report::finished_minutes(&disk_entry(&s, &running_or_last(&s)))
                .unwrap(),
        }]
    );
}

fn running_or_last(s: &Session<MemFs>) -> String {
    s.data
        .entries
        .iter()
        .max_by_key(|e| e.start)
        .unwrap()
        .id
        .clone()
}

#[test]
fn a_switch_is_a_stop_then_a_start() {
    let mut s = open(seeded(), at(0));
    s.start("p1", "A", "", at(0)).unwrap();
    let first = running_id(&s, at(0));
    s.take_timer_events();
    assert!(s.tray_switch("p2", &first, at(60)).unwrap());
    let second = running_id(&s, at(60));
    let events = s.take_timer_events();
    assert_eq!(
        kinds(&events),
        [("stopped", first.as_str()), ("started", second.as_str())]
    );
    // The same through a command with --switch.
    let r = control::handle(
        &mut s,
        &Request::Start {
            project: Some("p1".into()),
            title: None,
            content: None,
            switch: true,
        },
        at(120),
    );
    assert!(r.ok, "{r:?}");
    let third = running_id(&s, at(120));
    assert_eq!(
        kinds(&s.take_timer_events()),
        [("stopped", second.as_str()), ("started", third.as_str())]
    );
}

#[test]
fn what_was_running_when_opened_did_not_start_now() {
    let mut s = open(seeded(), at(0));
    s.start("p1", "A", "", at(0)).unwrap();
    let s2 = open(s.fs, at(2 * H));
    let mut s2 = s2;
    assert!(s2.take_timer_events().is_empty());
    s2.tray_stop(at(2 * H + 5)).unwrap();
    assert_eq!(kinds(&s2.take_timer_events())[0].0, "stopped");
}

#[test]
fn deleting_the_running_entry_is_not_a_stop() {
    let mut s = open(seeded(), at(0));
    s.start("p1", "A", "", at(0)).unwrap();
    let id = running_id(&s, at(0));
    s.take_timer_events();
    s.delete_entry(&id, at(30)).unwrap();
    assert!(s.take_timer_events().is_empty());
}

#[test]
fn pause_mark_counts_the_current_pause() {
    let mut s = open(seeded(), at(0));
    assert_eq!(s.pause_mark(at(0)), None);
    s.start("p1", "A", "", at(0)).unwrap();
    assert_eq!(s.pause_mark(at(10)), None, "running, not paused");
    s.pause(at(600)).unwrap();
    let m = s.pause_mark(at(600 + 15 * 60 + 59)).unwrap();
    assert_eq!(
        (m.paused_at, m.paused_minutes, m.started_at),
        (at(600), 15, at(0))
    );
    s.resume(at(2000)).unwrap();
    assert_eq!(s.pause_mark(at(2001)), None);
}

#[test]
fn day_mark_is_the_panels_today_total() {
    let mut s = open(seeded(), at(0));
    s.start("p1", "A", "", at(0)).unwrap();
    s.pause(at(1800)).unwrap();
    let now = at(3 * H);
    let m = s.day_mark(now);
    assert_eq!(m.worked_seconds, s.panel_state(now).today_total_seconds);
    assert_eq!(
        m.date,
        chrono::NaiveDate::from_ymd_opt(2026, 10, 6).unwrap()
    );
}
