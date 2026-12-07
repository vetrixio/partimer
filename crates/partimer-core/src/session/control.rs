//! What the command line (`partimer start|stop|status|records|stats|…`) asks of a session.
//! The timer actions reuse the panel / tray paths, so a command does exactly what the
//! matching button does, and a command that finds the timer already in the asked-for state
//! changes nothing.

use chrono::{DateTime, Datelike, Utc};

use super::{Session, WEEKDAYS, status_of, ymd};
use crate::control::{
    ClientTotalView, DayRecordsView, DayTotalView, ProjectRef, RangeQuery, RecordView,
    RecordsReport, StartError, StartResult, StatsReport, StatusView, TodayView,
};
use crate::duration::{format_hm, hours_decimal};
use crate::model::Id;
use crate::report::{self, DateSpan, RangeFilter};
use crate::storage::Fs;
use crate::views::{ProjectTotalView, TimerStatus};
use crate::zone::LocalZone;

/// `h:mm:ss`, as the panel and the records window show durations.
pub fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
}

/// Local time with its UTC offset, e.g. `2026-10-06T09:00:00+08:00`.
fn local_iso(zone: &dyn LocalZone, t: DateTime<Utc>) -> String {
    format!(
        "{}{}",
        zone.to_local(t).format("%Y-%m-%dT%H:%M:%S"),
        zone.offset_label(t)
    )
}

impl<F: Fs> Session<F> {
    /// Changes are refused while `data.json` must not be written (unreadable file, newer
    /// version): a command line has no panel to show the warning on.
    pub fn save_blocked(&self) -> bool {
        self.save_blocked
    }

    /// True when every change is on disk.
    pub fn saved(&self) -> bool {
        !self.dirty
    }

    pub fn project_ref(&self, project_id: &str) -> Option<ProjectRef> {
        let p = self.data.projects.iter().find(|p| p.id == project_id)?;
        let c = self.data.clients.iter().find(|c| c.id == p.client_id);
        let client_name = c.map(|c| c.name.clone()).unwrap_or_default();
        Some(ProjectRef {
            id: p.id.clone(),
            label: format!("{client_name}/{}", p.name),
            name: p.name.clone(),
            client_id: p.client_id.clone(),
            client_name,
            archived: p.archived || c.is_some_and(|c| c.archived),
        })
    }

    /// A project by id, by `客戶/專案` (also `客戶・專案`, as the tray shows it), or by a
    /// project name that only one project has.
    pub fn find_project(&self, query: &str) -> Result<Id, String> {
        let q = query.trim();
        if let Some(p) = self.data.projects.iter().find(|p| p.id == q) {
            return Ok(p.id.clone());
        }
        let by_label = q.split_once(['/', '・']).map(|(c, p)| (c.trim(), p.trim()));
        let matches: Vec<Id> = self
            .data
            .projects
            .iter()
            .filter(|p| match by_label {
                Some((client, project)) => {
                    p.name == project
                        && self
                            .data
                            .clients
                            .iter()
                            .any(|c| c.id == p.client_id && c.name == client)
                }
                None => p.name == q,
            })
            .map(|p| p.id.clone())
            .collect();
        match matches.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(format!(
                "找不到專案「{q}」，可以用 partimer projects 查看專案名稱"
            )),
            many => {
                let labels: Vec<String> = many
                    .iter()
                    .filter_map(|id| self.project_ref(id))
                    .map(|r| r.label)
                    .collect();
                Err(format!(
                    "有 {} 個專案都叫「{q}」（{}），請用「客戶/專案」或專案 id 指定",
                    many.len(),
                    labels.join("、")
                ))
            }
        }
    }

    /// A client by id or by its (unique) name.
    pub fn find_client(&self, query: &str) -> Result<Id, String> {
        let q = query.trim();
        if let Some(c) = self.data.clients.iter().find(|c| c.id == q) {
            return Ok(c.id.clone());
        }
        let matches: Vec<&Id> = self
            .data
            .clients
            .iter()
            .filter(|c| c.name == q)
            .map(|c| &c.id)
            .collect();
        match matches.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(format!(
                "找不到客戶「{q}」，可以用 partimer projects 查看客戶名稱"
            )),
            many => Err(format!(
                "有 {} 個客戶都叫「{q}」，請用客戶 id 指定",
                many.len()
            )),
        }
    }

    /// The project START would use right now (the panel's selection).
    pub fn selected_project(&self) -> Option<ProjectRef> {
        self.selected_project_id()
            .and_then(|id| self.project_ref(&id))
    }

    /// START. `project` defaults to the panel's selection; `title` / `content` default to the
    /// panel's fields (its unsaved text included), exactly as pressing START uses them.
    /// Timing the same project already: nothing changes. Timing another project: refused,
    /// unless `switch`, which is the tray's confirmed switch (the current entry ends with the
    /// panel's text and the new one starts with the project's last title).
    pub fn control_start(
        &mut self,
        project: Option<&str>,
        title: Option<&str>,
        content: Option<&str>,
        switch: bool,
        now: DateTime<Utc>,
    ) -> Result<StartResult, StartError> {
        let project_id = match project {
            Some(id) => id.to_string(),
            None => self
                .selected_project_id()
                .ok_or_else(|| StartError::Failed("還沒有任何專案，請先在 app 建立專案".into()))?,
        };
        if let Some(running) = self.running() {
            if running.project_id == project_id {
                return Ok(StartResult::AlreadyRunning);
            }
            if !switch {
                let running_project = self
                    .project_ref(&running.project_id)
                    .map(|r| r.label)
                    .unwrap_or_default();
                return Err(StartError::Conflict { running_project });
            }
            let running_entry = running.id.clone();
            self.tray_switch(&project_id, &running_entry, now)
                .map_err(StartError::Failed)?;
            if title.is_some() || content.is_some() {
                let t = title.map_or_else(|| self.draft.title.clone(), str::to_string);
                let c = content.map_or_else(|| self.draft.content.clone(), str::to_string);
                self.save_draft(&t, &c, now).map_err(StartError::Failed)?;
            }
            return Ok(StartResult::Switched);
        }
        // Same as the tray: select the project like the panel's picker does, then START with
        // the fields as they now are.
        let (t, c) = (self.draft.title.clone(), self.draft.content.clone());
        self.select_project(&project_id, &t, &c, now)
            .map_err(StartError::Failed)?;
        let t = title.map_or_else(|| self.draft.title.clone(), str::to_string);
        let c = content.map_or_else(|| self.draft.content.clone(), str::to_string);
        self.start(&project_id, &t, &c, now)
            .map_err(StartError::Failed)?;
        Ok(StartResult::Started)
    }

    pub fn status_view(&self, now: DateTime<Utc>) -> StatusView {
        let z = self.zone.as_ref();
        let running = self.running();
        let elapsed = running.map_or(0, |e| crate::duration::effective_seconds(e, now));
        let today_seconds = report::today_total_seconds(&self.data, z, now);
        StatusView {
            status: running.map_or(TimerStatus::Idle, status_of),
            running: running.map(|e| self.record_view(e, now)),
            elapsed_seconds: elapsed,
            elapsed: clock(elapsed),
            selected_project: self.selected_project(),
            draft_saved: self.draft_saved(),
            today: TodayView {
                date: ymd(crate::zone::local_date(z, now)),
                total_seconds: today_seconds,
                total: clock(today_seconds),
                count: report::today_entries(&self.data, z, now).len(),
            },
            notices: self.notices.clone(),
        }
    }

    fn range_filter(&self, q: &RangeQuery) -> RangeFilter {
        RangeFilter {
            span: DateSpan {
                from: q.from,
                to: q.to,
            },
            client_id: q.client_id.clone(),
            project_id: q.project_id.clone(),
        }
    }

    fn record_view(&self, e: &crate::model::Entry, now: DateTime<Utc>) -> RecordView {
        let z = self.zone.as_ref();
        RecordView {
            entry: self.entry_view(e, now),
            duration: clock(crate::duration::effective_seconds(e, now)),
            minutes: report::finished_minutes(e),
            start: local_iso(z, e.start),
            end: e.end.map(|t| local_iso(z, t)),
        }
    }

    pub fn entry_record(&self, id: &str, now: DateTime<Utc>) -> Option<RecordView> {
        let e = self.data.entries.iter().find(|e| e.id == id)?;
        Some(self.record_view(e, now))
    }

    /// The records window's list for any range of days: newest day first, newest entry first,
    /// running entry listed but not counted.
    pub fn records_report(&self, q: &RangeQuery, now: DateTime<Utc>) -> RecordsReport {
        let filter = self.range_filter(q);
        let z = self.zone.as_ref();
        let summary = report::summarize_in(&self.data, &filter, z);
        let days: Vec<DayRecordsView> = report::day_groups_in(&self.data, &filter, z)
            .into_iter()
            .map(|(d, entries)| {
                let minutes = entries
                    .iter()
                    .filter_map(|e| report::finished_minutes(e))
                    .sum();
                DayRecordsView {
                    date: ymd(d),
                    weekday: WEEKDAYS[d.weekday().num_days_from_monday() as usize].to_string(),
                    total_minutes: minutes,
                    total_hm: format_hm(minutes),
                    entries: entries
                        .into_iter()
                        .map(|e| self.record_view(e, now))
                        .collect(),
                }
            })
            .collect();
        RecordsReport {
            query: q.clone(),
            total_minutes: summary.total_minutes,
            total_hm: format_hm(summary.total_minutes),
            total_hours: hours_decimal(summary.total_minutes),
            entry_count: days.iter().map(|d| d.entries.len()).sum(),
            days,
        }
    }

    /// The records window's totals (finished entries, each rounded to minutes, then summed)
    /// for any range of days, also split by client and by day.
    pub fn stats_report(&self, q: &RangeQuery, now: DateTime<Utc>) -> StatsReport {
        let filter = self.range_filter(q);
        let z = self.zone.as_ref();
        let summary = report::summarize_in(&self.data, &filter, z);
        let per_project: Vec<ProjectTotalView> = summary
            .per_project
            .iter()
            .map(|(pid, minutes)| {
                let (project, client, color) = self.labels(pid);
                ProjectTotalView {
                    project_id: pid.clone(),
                    label: format!("{client} / {project}"),
                    color,
                    minutes: *minutes,
                    hm: format_hm(*minutes),
                    hours: hours_decimal(*minutes),
                }
            })
            .collect();

        let mut per_client: Vec<ClientTotalView> = Vec::new();
        for (pid, minutes) in &summary.per_project {
            let client_id = self
                .data
                .projects
                .iter()
                .find(|p| &p.id == pid)
                .map(|p| p.client_id.clone())
                .unwrap_or_default();
            match per_client.iter_mut().find(|c| c.client_id == client_id) {
                Some(c) => c.minutes += minutes,
                None => per_client.push(ClientTotalView {
                    name: self.labels(pid).1,
                    client_id,
                    minutes: *minutes,
                    hm: String::new(),
                    hours: String::new(),
                }),
            }
        }
        for c in &mut per_client {
            c.hm = format_hm(c.minutes);
            c.hours = hours_decimal(c.minutes);
        }
        per_client.sort_by(|a, b| b.minutes.cmp(&a.minutes).then(a.name.cmp(&b.name)));

        let groups = report::day_groups_in(&self.data, &filter, z);
        let per_day: Vec<DayTotalView> = groups
            .iter()
            .map(|(d, entries)| {
                let minutes: i64 = entries
                    .iter()
                    .filter_map(|e| report::finished_minutes(e))
                    .sum();
                DayTotalView {
                    date: ymd(*d),
                    weekday: WEEKDAYS[d.weekday().num_days_from_monday() as usize].to_string(),
                    minutes,
                    hm: format_hm(minutes),
                    hours: hours_decimal(minutes),
                    count: entries.iter().filter(|e| e.end.is_some()).count(),
                }
            })
            .collect();
        let running = groups
            .iter()
            .flat_map(|(_, es)| es.iter())
            .find(|e| e.end.is_none())
            .map(|e| self.record_view(e, now));
        let status = self.status_view(now);
        StatsReport {
            query: q.clone(),
            total_minutes: summary.total_minutes,
            total_hm: format_hm(summary.total_minutes),
            total_hours: hours_decimal(summary.total_minutes),
            finished_count: per_day.iter().map(|d| d.count).sum(),
            per_project,
            per_client,
            per_day,
            running,
            today: status.today,
        }
    }

    /// Clients and projects as the settings window lists them, with the panel's selection.
    pub fn projects_list(&self, include_archived: bool) -> Vec<ProjectRef> {
        let mut out: Vec<ProjectRef> = self
            .data
            .projects
            .iter()
            .filter_map(|p| self.project_ref(&p.id))
            .filter(|r| include_archived || !r.archived)
            .collect();
        out.sort_by(|a, b| a.client_name.cmp(&b.client_name).then(a.name.cmp(&b.name)));
        out
    }
}
