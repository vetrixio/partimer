//! Command-line control (`partimer status|start|stop|pause|resume|records|stats|projects`).
//!
//! One request type and one handler serve both cases:
//! - the app is running: the command line sends the request to the app over a local
//!   connection (see `endpoint`), and the app answers it with its own session, so a command
//!   does what the matching button does and every window updates right away;
//! - the app is not running: the command line opens the data folder with the same `Session`
//!   the app uses and answers the request itself (see `cli`).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::model::Id;
use crate::session::Session;
use crate::storage::Fs;
use crate::views::{EntryView, Notice, ProjectTotalView, TimerStatus};

pub mod cli;
pub mod endpoint;
pub mod mcp;
mod procs;
pub mod readonly;

/// Version of this build; the app and the command line are the same binary.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---- requests ----

/// Who asked: told to the webhook's started/stopped events (`app` is the app's own buttons
/// and tray menu, which never go through a request).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    App,
    #[default]
    Cli,
    Mcp,
}

impl Source {
    pub fn as_str(self) -> &'static str {
        match self {
            Source::App => "app",
            Source::Cli => "cli",
            Source::Mcp => "mcp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "command",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    Status,
    Start {
        /// Project id, `客戶/專案`, or a unique project name. `None`: the panel's selection.
        #[serde(default)]
        project: Option<String>,
        /// `None`: the panel's field as it is (unsaved text included).
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        content: Option<String>,
        /// End the entry of another project that is timing and start this one.
        #[serde(default)]
        switch: bool,
    },
    Stop,
    Pause,
    Resume,
    Records(RangeArgs),
    Stats(RangeArgs),
    Projects {
        #[serde(default)]
        all: bool,
    },
}

impl Request {
    /// Whether the request may change data.
    pub fn mutates(&self) -> bool {
        matches!(
            self,
            Request::Start { .. } | Request::Stop | Request::Pause | Request::Resume
        )
    }

    pub fn name(&self) -> &'static str {
        match self {
            Request::Status => "status",
            Request::Start { .. } => "start",
            Request::Stop => "stop",
            Request::Pause => "pause",
            Request::Resume => "resume",
            Request::Records(_) => "records",
            Request::Stats(_) => "stats",
            Request::Projects { .. } => "projects",
        }
    }
}

/// Inclusive range of local start dates, optionally limited to a client or a project
/// (given as id or name, resolved by the session that answers).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeArgs {
    pub from: NaiveDate,
    pub to: NaiveDate,
    #[serde(default)]
    pub client: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
}

/// `RangeArgs` with the names resolved to ids.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeQuery {
    pub from: NaiveDate,
    pub to: NaiveDate,
    pub client_id: Option<Id>,
    pub project_id: Option<Id>,
}

// ---- replies ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    /// The command line was used wrongly (exit code 2).
    Usage,
    /// The request was understood but could not be done (exit code 1).
    Failed,
    /// Starting while another project is timing, without `--switch` (exit code 3).
    Conflict,
    /// The running app cannot take commands: an older version, or it does not answer
    /// (exit code 4).
    Unavailable,
}

impl ErrorKind {
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorKind::Failed => 1,
            ErrorKind::Usage => 2,
            ErrorKind::Conflict => 3,
            ErrorKind::Unavailable => 4,
        }
    }
}

/// How the command line reached the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Answered by the running app.
    App,
    /// The app is not running: the command line used the data folder itself.
    Direct,
    /// An app that cannot take commands is running: data was only read, never written.
    ReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    Started,
    Switched,
    AlreadyRunning,
    Stopped,
    Paused,
    AlreadyPaused,
    Resumed,
    NotPaused,
    /// Stop / pause / resume with nothing timing.
    NotRunning,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    pub ok: bool,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorKind>,
    /// Whether data changed.
    pub changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Outcome>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The entry that was started, stopped, paused or resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<RecordView>,
    /// The timer after the command (timer commands and `status`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<StatusView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub records: Option<RecordsReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<StatsReport>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<Vec<ProjectRef>>,
    /// Version of the app that answered (app mode only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_version: Option<String>,
}

impl Reply {
    pub fn ok(command: &str, message: impl Into<String>) -> Self {
        Reply {
            ok: true,
            command: command.to_string(),
            mode: None,
            error: None,
            changed: false,
            result: None,
            message: message.into(),
            warnings: Vec::new(),
            entry: None,
            status: None,
            records: None,
            stats: None,
            projects: None,
            app_version: None,
        }
    }

    pub fn error(command: &str, kind: ErrorKind, message: impl Into<String>) -> Self {
        Reply {
            ok: false,
            error: Some(kind),
            ..Reply::ok(command, message)
        }
    }

    pub fn exit_code(&self) -> i32 {
        match (self.ok, self.error) {
            (true, _) => 0,
            (false, Some(kind)) => kind.exit_code(),
            (false, None) => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRef {
    pub id: Id,
    pub name: String,
    pub client_id: Id,
    pub client_name: String,
    /// `客戶/專案`; also accepted by `--project`.
    pub label: String,
    /// The project or its client is archived (hidden from the panel; cannot be started).
    pub archived: bool,
}

/// An entry as the records window lists it, plus full local times.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordView {
    #[serde(flatten)]
    pub entry: EntryView,
    /// `seconds` as `h:mm:ss`, as the windows show it.
    pub duration: String,
    /// What the entry adds to totals (rounded to minutes); `None` while it is running.
    pub minutes: Option<i64>,
    /// Local start with its UTC offset, e.g. `2026-10-06T09:00:00+08:00`.
    pub start: String,
    pub end: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayView {
    pub date: String,
    /// The panel's 今日總計: today's entries plus the running one, in seconds, not rounded.
    pub total_seconds: i64,
    pub total: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusView {
    pub status: TimerStatus,
    pub running: Option<RecordView>,
    pub elapsed_seconds: i64,
    pub elapsed: String,
    /// The project START uses when no project is given.
    pub selected_project: Option<ProjectRef>,
    /// False when the panel has title/content typed but not saved yet.
    pub draft_saved: bool,
    pub today: TodayView,
    /// What the panel shows at the top (data-safety warnings and info).
    pub notices: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayRecordsView {
    pub date: String,
    pub weekday: String,
    pub total_minutes: i64,
    pub total_hm: String,
    pub entries: Vec<RecordView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordsReport {
    pub query: RangeQuery,
    pub total_minutes: i64,
    pub total_hm: String,
    pub total_hours: String,
    pub entry_count: usize,
    pub days: Vec<DayRecordsView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientTotalView {
    pub client_id: Id,
    pub name: String,
    pub minutes: i64,
    pub hm: String,
    pub hours: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DayTotalView {
    pub date: String,
    pub weekday: String,
    pub minutes: i64,
    pub hm: String,
    pub hours: String,
    /// Finished entries that day.
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsReport {
    pub query: RangeQuery,
    pub total_minutes: i64,
    pub total_hm: String,
    pub total_hours: String,
    pub finished_count: usize,
    pub per_project: Vec<ProjectTotalView>,
    pub per_client: Vec<ClientTotalView>,
    pub per_day: Vec<DayTotalView>,
    /// The running entry if it started in the range; never part of the totals.
    pub running: Option<RecordView>,
    pub today: TodayView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartResult {
    Started,
    AlreadyRunning,
    Switched,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// Another project is timing (its `客戶/專案`).
    Conflict {
        running_project: String,
    },
    Failed(String),
}

// ---- handling ----

const SAVE_BLOCKED: &str =
    "資料檔目前不能寫入（無法讀取或由較新版本建立），沒有變更。請打開 app 看面板上方的說明。";

/// Answer a request with `session`. The caller broadcasts the change when `changed`, and
/// (when nobody will retry the save) checks `Session::saved` afterwards.
pub fn handle<F: Fs>(s: &mut Session<F>, req: &Request, now: DateTime<Utc>) -> Reply {
    let cmd = req.name();
    if req.mutates() && s.save_blocked() {
        return Reply::error(cmd, ErrorKind::Failed, SAVE_BLOCKED);
    }
    let mut reply = match req {
        Request::Status => {
            let st = s.status_view(now);
            let msg = match &st.running {
                Some(r) => format!(
                    "{}：{}/{}，已計時 {}",
                    if st.status == TimerStatus::Paused {
                        "暫停中"
                    } else {
                        "計時中"
                    },
                    r.entry.client_name,
                    r.entry.project_name,
                    st.elapsed
                ),
                None => "沒有在計時".to_string(),
            };
            Reply::ok(cmd, msg)
        }
        Request::Start {
            project,
            title,
            content,
            switch,
        } => start(
            s,
            project.as_deref(),
            title.as_deref(),
            content.as_deref(),
            *switch,
            now,
        ),
        Request::Stop => stop(s, now),
        Request::Pause | Request::Resume => pause_resume(s, matches!(req, Request::Pause), now),
        Request::Records(args) => match resolve_range(s, args) {
            Ok(q) => {
                let r = s.records_report(&q, now);
                let mut reply = Reply::ok(
                    cmd,
                    format!(
                        "{} ～ {}：{} 筆，合計 {}（{} 小時）",
                        q.from, q.to, r.entry_count, r.total_hm, r.total_hours
                    ),
                );
                reply.records = Some(r);
                reply
            }
            Err((kind, e)) => Reply::error(cmd, kind, e),
        },
        Request::Stats(args) => match resolve_range(s, args) {
            Ok(q) => {
                let r = s.stats_report(&q, now);
                let mut reply = Reply::ok(
                    cmd,
                    format!(
                        "{} ～ {}：合計 {}（{} 小時），已結束 {} 筆",
                        q.from, q.to, r.total_hm, r.total_hours, r.finished_count
                    ),
                );
                reply.stats = Some(r);
                reply
            }
            Err((kind, e)) => Reply::error(cmd, kind, e),
        },
        Request::Projects { all } => {
            let list = s.projects_list(*all);
            let mut reply = Reply::ok(cmd, format!("{} 個專案", list.len()));
            reply.projects = Some(list);
            reply
        }
    };
    if matches!(
        req,
        Request::Status | Request::Start { .. } | Request::Stop | Request::Pause | Request::Resume
    ) {
        reply.status = Some(s.status_view(now));
    }
    reply
}

fn label_of<F: Fs>(s: &Session<F>, project_id: &str) -> String {
    s.project_ref(project_id)
        .map(|r| r.label)
        .unwrap_or_default()
}

fn running_entry<F: Fs>(s: &Session<F>, now: DateTime<Utc>) -> Option<RecordView> {
    s.status_view(now).running
}

fn start<F: Fs>(
    s: &mut Session<F>,
    project: Option<&str>,
    title: Option<&str>,
    content: Option<&str>,
    switch: bool,
    now: DateTime<Utc>,
) -> Reply {
    let cmd = "start";
    let project_id = match project.map(|q| s.find_project(q)).transpose() {
        Ok(id) => id,
        Err(e) => return Reply::error(cmd, ErrorKind::Failed, e),
    };
    let before = running_entry(s, now);
    match s.control_start(project_id.as_deref(), title, content, switch, now) {
        Ok(StartResult::AlreadyRunning) => {
            let message = match &before {
                Some(r) => format!(
                    "已經在計時 {}/{}（已計時 {}），沒有變更",
                    r.entry.client_name, r.entry.project_name, r.duration
                ),
                None => "已經在計時，沒有變更".to_string(),
            };
            let mut reply = Reply::ok(cmd, message);
            if title.is_some() || content.is_some() {
                reply
                    .warnings
                    .push("已經在計時，--title／--content 沒有寫入".to_string());
            }
            reply.result = Some(Outcome::AlreadyRunning);
            reply.entry = before.clone();
            reply
        }
        Ok(result @ (StartResult::Started | StartResult::Switched)) => {
            let now_running = running_entry(s, now);
            let label = now_running
                .as_ref()
                .map(|r| label_of(s, &r.entry.project_id))
                .unwrap_or_default();
            let mut reply = match (&result, &before) {
                (StartResult::Switched, Some(old)) => {
                    let mut reply = Reply::ok(
                        cmd,
                        format!(
                            "已結束 {}/{}，改記 {label}",
                            old.entry.client_name, old.entry.project_name
                        ),
                    );
                    reply.result = Some(Outcome::Switched);
                    reply
                }
                _ => {
                    let mut reply = Reply::ok(cmd, format!("開始計時：{label}"));
                    reply.result = Some(Outcome::Started);
                    reply
                }
            };
            reply.changed = true;
            reply.entry = now_running;
            reply
        }
        Err(StartError::Conflict { running_project }) => {
            let target = project_id
                .as_deref()
                .map(|id| label_of(s, id))
                .unwrap_or_default();
            Reply::error(
                cmd,
                ErrorKind::Conflict,
                format!(
                    "目前正在計時 {running_project}，沒有變更。要結束它並改記 {target}，請加 --switch"
                ),
            )
        }
        Err(StartError::Failed(e)) => Reply::error(cmd, ErrorKind::Failed, e),
    }
}

fn stop<F: Fs>(s: &mut Session<F>, now: DateTime<Utc>) -> Reply {
    let cmd = "stop";
    let Some(before) = running_entry(s, now) else {
        let mut reply = Reply::ok(cmd, "目前沒有在計時，沒有變更");
        reply.result = Some(Outcome::NotRunning);
        return reply;
    };
    match s.tray_stop(now) {
        Ok(true) => {
            let entry = s.entry_record(&before.entry.id, now);
            let duration = entry.as_ref().map_or(String::new(), |e| e.duration.clone());
            let mut reply = Reply::ok(
                cmd,
                format!(
                    "已停止計時：{}/{}，這筆 {duration}",
                    before.entry.client_name, before.entry.project_name
                ),
            );
            reply.changed = true;
            reply.result = Some(Outcome::Stopped);
            reply.entry = entry;
            reply
        }
        Ok(false) => {
            let mut reply = Reply::ok(cmd, "目前沒有在計時，沒有變更");
            reply.result = Some(Outcome::NotRunning);
            reply
        }
        Err(e) => Reply::error(cmd, ErrorKind::Failed, e),
    }
}

fn pause_resume<F: Fs>(s: &mut Session<F>, pause: bool, now: DateTime<Utc>) -> Reply {
    let cmd = if pause { "pause" } else { "resume" };
    let Some(before) = running_entry(s, now) else {
        let mut reply = Reply::ok(cmd, "目前沒有在計時，沒有變更");
        reply.result = Some(Outcome::NotRunning);
        return reply;
    };
    let label = format!("{}/{}", before.entry.client_name, before.entry.project_name);
    let done = if pause {
        s.tray_pause(now)
    } else {
        s.tray_resume(now)
    };
    let (outcome, message) = match (done, pause) {
        (Ok(true), true) => (Outcome::Paused, format!("已暫停：{label}")),
        (Ok(true), false) => (Outcome::Resumed, format!("已繼續計時：{label}")),
        (Ok(false), true) => (
            Outcome::AlreadyPaused,
            format!("{label} 已經在暫停中，沒有變更"),
        ),
        (Ok(false), false) => (
            Outcome::NotPaused,
            format!("{label} 正在計時，沒有暫停，沒有變更"),
        ),
        (Err(e), _) => return Reply::error(cmd, ErrorKind::Failed, e),
    };
    let mut reply = Reply::ok(cmd, message);
    reply.changed = matches!(outcome, Outcome::Paused | Outcome::Resumed);
    reply.result = Some(outcome);
    reply.entry = s.entry_record(&before.entry.id, now);
    reply
}

/// Names resolved to ids, or the error to reply with.
fn resolve_range<F: Fs>(s: &Session<F>, a: &RangeArgs) -> Result<RangeQuery, (ErrorKind, String)> {
    if a.from > a.to {
        return Err((
            ErrorKind::Usage,
            format!("開始日期 {} 晚於結束日期 {}", a.from, a.to),
        ));
    }
    let failed = |e| (ErrorKind::Failed, e);
    let project_id = a
        .project
        .as_deref()
        .map(|p| s.find_project(p))
        .transpose()
        .map_err(failed)?;
    let client_id = a
        .client
        .as_deref()
        .map(|c| s.find_client(c))
        .transpose()
        .map_err(failed)?;
    Ok(RangeQuery {
        from: a.from,
        to: a.to,
        client_id,
        project_id,
    })
}
