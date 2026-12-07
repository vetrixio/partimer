//! Webhook: the app POSTs a small JSON body to one URL the user pasted into the settings
//! window when something happens to the timer. Each kind of event has its own switch:
//!
//! | event | default | body (besides `"event"`) |
//! |---|---|---|
//! | `partimer.hour_reached` | on | `hours`, `startedAt` — each whole worked hour of an entry |
//! | `partimer.started` | off | `startedAt`, `source` |
//! | `partimer.stopped` | off | `startedAt`, `endedAt`, `workedMinutes`, `source` |
//! | `partimer.paused_too_long` | off | `startedAt`, `pausedMinutes` — once per pause |
//! | `partimer.daily_hours_reached` | off | `date`, `hours` — once a day |
//!
//! `source` is `app` (panel, tray), `cli` or `mcp`. No project, client, title or content is
//! ever sent.
//!
//! - The URL is a secret: it lives only in `webhook.json` in the data folder (readable by
//!   the user only), never in `data.json`, so backups, 轉出資料 and CSV exports never carry
//!   it. It is never logged or shown in full. Neither the command line nor MCP can read or
//!   change anything in this file.
//! - Hours, pauses and days are tracked whether or not a URL is set or the switch is on, so
//!   setting a URL or turning a switch on never sends what already happened. What was sent is
//!   kept in the same file, so a restart never sends it again. When several hours went by
//!   unseen (sleep, the app started late) only the newest is sent.
//! - Starts and stops are noticed when the app saves them (see `Session::take_timer_events`);
//!   a start or stop made from the command line while the app was closed is not sent later.
//! - Sending happens off the app's threads with a few retries; failures change nothing else.
//!
//! The same events can also go to a program on this computer (本機通知, see `local`), on
//! its own switch and without a URL. Both share the switches, thresholds and the record of
//! what was seen. Starts and stops made through MCP are not sent there: the bot that would
//! be woken is the one that made them.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::model::Id;

pub mod local;

pub const FILE: &str = "webhook.json";
pub const EVENT: &str = "partimer.hour_reached";
pub const EVENT_STARTED: &str = "partimer.started";
pub const EVENT_STOPPED: &str = "partimer.stopped";
pub const EVENT_PAUSED_TOO_LONG: &str = "partimer.paused_too_long";
pub const EVENT_DAILY_HOURS: &str = "partimer.daily_hours_reached";
const MAX_URL_LEN: usize = 2048;
pub const PAUSE_MINUTES: (u32, u32) = (1, 1440);
pub const DAILY_HOURS: (u32, u32) = (1, 24);

/// The running entry's progress, as the hourly reminder counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HourMark {
    pub entry_id: Id,
    pub started_at: DateTime<Utc>,
    /// Whole hours of worked time, at least 1.
    pub hours: i64,
}

/// The running entry is paused (since `paused_at`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseMark {
    pub entry_id: Id,
    pub started_at: DateTime<Utc>,
    pub paused_at: DateTime<Utc>,
    pub paused_minutes: i64,
}

/// Today's worked time as the panel's 今日總計 shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayMark {
    pub date: NaiveDate,
    pub worked_seconds: i64,
}

/// An entry started or ended (see `Session::take_timer_events`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimerEvent {
    Started {
        entry_id: Id,
        started_at: DateTime<Utc>,
    },
    Stopped {
        entry_id: Id,
        started_at: DateTime<Utc>,
        ended_at: DateTime<Utc>,
        /// As the records window counts it (rounded to minutes).
        worked_minutes: i64,
    },
}

/// What one tick saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observed {
    pub hour: Option<HourMark>,
    pub pause: Option<PauseMark>,
    pub day: DayMark,
}

/// The switches and thresholds the settings window edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Options {
    pub hour_reached: bool,
    pub started: bool,
    pub stopped: bool,
    pub paused_too_long: bool,
    pub pause_minutes: u32,
    pub daily_hours_reached: bool,
    pub daily_hours: u32,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            hour_reached: true,
            started: false,
            stopped: false,
            paused_too_long: false,
            pause_minutes: 15,
            daily_hours_reached: false,
            daily_hours: 8,
        }
    }
}

impl Options {
    fn check(&self) -> Result<(), String> {
        let in_range = |v: u32, (lo, hi): (u32, u32)| (lo..=hi).contains(&v);
        if !in_range(self.pause_minutes, PAUSE_MINUTES) {
            return Err(format!(
                "暫停分鐘數要在 {} 到 {} 之間",
                PAUSE_MINUTES.0, PAUSE_MINUTES.1
            ));
        }
        if !in_range(self.daily_hours, DAILY_HOURS) {
            return Err(format!(
                "每日時數要在 {} 到 {} 之間",
                DAILY_HOURS.0, DAILY_HOURS.1
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sent {
    entry_id: Id,
    hours: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PauseSent {
    entry_id: Id,
    paused_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(default)]
    events: Options,
    /// Last hour seen (hour_reached).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sent: Option<Sent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_pause: Option<PauseSent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_daily: Option<NaiveDate>,
    /// 本機通知. A part that cannot be read counts as off instead of losing the URL.
    #[serde(default, deserialize_with = "lenient")]
    local: local::Settings,
}

fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

/// Where a delivery goes.
#[derive(Clone, PartialEq, Eq)]
enum To {
    Webhook(String),
    Local(local::Target),
}

/// One event to send: a POST to the webhook or a 本機通知.
#[derive(Clone, PartialEq, Eq)]
pub struct Delivery {
    to: To,
    pub body: String,
    /// The event name, for logs.
    pub event: &'static str,
}

// Never print the URL, not even in debug output.
impl std::fmt::Debug for Delivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let to = match &self.to {
            To::Webhook(_) => "webhook <hidden>".to_string(),
            To::Local(t) => format!("{t:?}"),
        };
        f.debug_struct("Delivery")
            .field("to", &to)
            .field("body", &self.body)
            .finish()
    }
}

impl Delivery {
    /// `webhook` or `local`, for logs and tests.
    pub fn channel(&self) -> &'static str {
        match self.to {
            To::Webhook(_) => "webhook",
            To::Local(_) => "local",
        }
    }
}

fn iso(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn payload(mark: &HourMark) -> String {
    json!({
        "event": EVENT,
        "hours": mark.hours,
        "startedAt": iso(mark.started_at),
    })
    .to_string()
}

fn timer_payload(event: &TimerEvent, source: &str) -> (&'static str, String) {
    match event {
        TimerEvent::Started { started_at, .. } => (
            EVENT_STARTED,
            json!({"event": EVENT_STARTED, "startedAt": iso(*started_at), "source": source})
                .to_string(),
        ),
        TimerEvent::Stopped {
            started_at,
            ended_at,
            worked_minutes,
            ..
        } => (
            EVENT_STOPPED,
            json!({
                "event": EVENT_STOPPED,
                "startedAt": iso(*started_at),
                "endedAt": iso(*ended_at),
                "workedMinutes": worked_minutes,
                "source": source,
            })
            .to_string(),
        ),
    }
}

/// Trimmed URL, or why it cannot be used.
pub fn validate_url(input: &str) -> Result<String, String> {
    let url = input.trim();
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or("網址要以 https:// 或 http:// 開頭")?;
    if rest.is_empty() || rest.starts_with('/') {
        return Err("網址缺少主機名稱".into());
    }
    if url.chars().any(char::is_whitespace) {
        return Err("網址裡不能有空白".into());
    }
    if url.len() > MAX_URL_LEN {
        return Err("網址太長".into());
    }
    Ok(url.to_string())
}

/// What the settings window shows: scheme and host only, e.g. `https://example.com/••••`.
pub fn mask(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    // Credentials in the host part (`user:pass@host`) are hidden too.
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    format!("{scheme}://{host}/••••")
}

/// `webhook.json` and what it says.
pub struct Webhook {
    path: PathBuf,
    stored: Stored,
}

impl Webhook {
    /// A missing or unreadable file counts as "no URL, nothing sent yet".
    pub fn load(dir: &Path) -> Webhook {
        let path = dir.join(FILE);
        let stored = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Webhook { path, stored }
    }

    pub fn configured(&self) -> bool {
        self.stored.url.is_some()
    }

    pub fn masked_url(&self) -> Option<String> {
        self.stored.url.as_deref().map(mask)
    }

    pub fn options(&self) -> &Options {
        &self.stored.events
    }

    /// Set (`Some`) or clear (`None`) the URL and save.
    pub fn set_url(&mut self, url: Option<&str>) -> Result<(), String> {
        let url = url.map(validate_url).transpose()?;
        let before = self.stored.url.clone();
        self.stored.url = url;
        if let Err(e) = self.save() {
            self.stored.url = before;
            return Err(format!("無法儲存 webhook 設定：{e}"));
        }
        Ok(())
    }

    /// 本機通知 as the settings window shows it (an unknown method shows as off).
    pub fn local_settings(&self) -> local::Settings {
        self.stored.local.shown()
    }

    /// Change 本機通知 and save. Nothing already seen is sent because of it.
    pub fn set_local(&mut self, settings: &local::Settings) -> Result<(), String> {
        let settings = settings.check()?;
        let before = std::mem::replace(&mut self.stored.local, settings);
        if let Err(e) = self.save() {
            self.stored.local = before;
            return Err(format!("無法儲存本機通知設定：{e}"));
        }
        Ok(())
    }

    /// Where events go now.
    fn targets(&self) -> Vec<To> {
        let mut out = Vec::new();
        if let Some(url) = &self.stored.url {
            out.push(To::Webhook(url.clone()));
        }
        if let Some(t) = self.stored.local.target() {
            out.push(To::Local(t));
        }
        out
    }

    /// Each event to each target.
    fn fan_out(items: Vec<(&'static str, String)>, targets: &[To]) -> Vec<Delivery> {
        items
            .into_iter()
            .flat_map(|(event, body)| {
                targets.iter().map(move |to| Delivery {
                    to: to.clone(),
                    body: body.clone(),
                    event,
                })
            })
            .collect()
    }

    /// Change the switches and thresholds and save. Nothing already seen is sent because of it.
    pub fn set_options(&mut self, options: Options) -> Result<(), String> {
        options.check()?;
        let before = std::mem::replace(&mut self.stored.events, options);
        if let Err(e) = self.save() {
            self.stored.events = before;
            return Err(format!("無法儲存 webhook 設定：{e}"));
        }
        Ok(())
    }

    /// Called every tick with what the session shows now. Returns what to send: each hour of
    /// an entry, each pause and each day at most once (to each target).
    pub fn on_tick(&mut self, seen: &Observed) -> Vec<Delivery> {
        let mut out = Vec::new();
        let mut changed = false;
        let o = self.stored.events.clone();

        if let Some(mark) = seen.hour.as_ref().filter(|m| m.hours >= 1) {
            let sent = self
                .stored
                .last_sent
                .as_ref()
                .is_some_and(|s| s.entry_id == mark.entry_id && s.hours >= mark.hours);
            if !sent {
                self.stored.last_sent = Some(Sent {
                    entry_id: mark.entry_id.clone(),
                    hours: mark.hours,
                });
                changed = true;
                if o.hour_reached {
                    out.push((EVENT, payload(mark)));
                }
            }
        }

        if let Some(p) = seen
            .pause
            .as_ref()
            .filter(|p| p.paused_minutes >= i64::from(o.pause_minutes))
        {
            let sent = self
                .stored
                .last_pause
                .as_ref()
                .is_some_and(|s| s.entry_id == p.entry_id && s.paused_at == p.paused_at);
            if !sent {
                self.stored.last_pause = Some(PauseSent {
                    entry_id: p.entry_id.clone(),
                    paused_at: p.paused_at,
                });
                changed = true;
                if o.paused_too_long {
                    out.push((
                        EVENT_PAUSED_TOO_LONG,
                        json!({
                            "event": EVENT_PAUSED_TOO_LONG,
                            "startedAt": iso(p.started_at),
                            "pausedMinutes": p.paused_minutes,
                        })
                        .to_string(),
                    ));
                }
            }
        }

        let day = &seen.day;
        if day.worked_seconds >= i64::from(o.daily_hours) * 3600
            && self.stored.last_daily != Some(day.date)
        {
            self.stored.last_daily = Some(day.date);
            changed = true;
            if o.daily_hours_reached {
                out.push((
                    EVENT_DAILY_HOURS,
                    json!({
                        "event": EVENT_DAILY_HOURS,
                        "date": day.date.format("%Y-%m-%d").to_string(),
                        "hours": o.daily_hours,
                    })
                    .to_string(),
                ));
            }
        }

        let targets = self.targets();
        if targets.is_empty() {
            return Vec::new();
        }
        // Recorded before sending, so a crash or restart never sends it again.
        if changed && let Err(e) = self.save() {
            eprintln!(
                "partimer: webhook: cannot record what was sent: {}",
                e.kind()
            );
        }
        Self::fan_out(out, &targets)
    }

    /// Starts and stops the session reported, made by `source` (`app`, `cli`, `mcp`). Those
    /// made through MCP go to the webhook only.
    pub fn on_timer_events(&self, events: &[TimerEvent], source: &str) -> Vec<Delivery> {
        let mut targets = self.targets();
        if source == crate::control::Source::Mcp.as_str() {
            targets.retain(|t| matches!(t, To::Webhook(_)));
        }
        if targets.is_empty() {
            return Vec::new();
        }
        let o = &self.stored.events;
        let items = events
            .iter()
            .filter(|e| match e {
                TimerEvent::Started { .. } => o.started,
                TimerEvent::Stopped { .. } => o.stopped,
            })
            .map(|e| timer_payload(e, source))
            .collect();
        Self::fan_out(items, &targets)
    }

    fn save(&self) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(&self.stored).map_err(io::Error::other)?;
        crate::storage::write_private(&self.path, &bytes)
    }
}

/// How hard to try one delivery.
#[derive(Debug, Clone)]
pub struct Retry {
    pub attempts: u32,
    /// Wait before the 2nd, 3rd … attempt (the last value repeats).
    pub delays: Vec<Duration>,
    /// For one request, or for each command of a 本機通知.
    pub timeout: Duration,
}

impl Default for Retry {
    fn default() -> Self {
        Retry {
            attempts: 3,
            delays: vec![Duration::from_secs(5), Duration::from_secs(30)],
            timeout: Duration::from_secs(10),
        }
    }
}

/// A failure, described without the URL.
fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(code) => format!("HTTP {code}"),
        ureq::Error::Timeout(_) => "timeout".into(),
        ureq::Error::HostNotFound => "host not found".into(),
        ureq::Error::ConnectionFailed => "connection failed".into(),
        ureq::Error::Io(io) => format!("io {:?}", io.kind()),
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) => "tls error".into(),
        _ => "request failed".into(),
    }
}

/// POST once; `Ok` on a 2xx answer.
fn post(url: &str, d: &Delivery, timeout: Duration) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // A webhook answers itself; following a redirect could send the hour elsewhere.
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(d.body.as_bytes())
        .map_err(|e| describe(&e))?;
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(format!("HTTP {status}"))
    }
}

/// Deliver with retries (blocking). Returns the last failure when every attempt failed, or
/// when a 本機通知 may already have arrived (it is not tried again then).
pub fn deliver(d: &Delivery, retry: &Retry) -> Result<(), String> {
    deliver_with(d, retry, local::find_orca)
}

fn deliver_with(
    d: &Delivery,
    retry: &Retry,
    find_orca: impl Fn() -> Option<PathBuf>,
) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..retry.attempts.max(1) {
        if attempt > 0 {
            let i = (attempt as usize - 1).min(retry.delays.len().saturating_sub(1));
            std::thread::sleep(retry.delays.get(i).copied().unwrap_or_default());
        }
        let (result, again) = match &d.to {
            To::Webhook(url) => (post(url, d, retry.timeout), true),
            To::Local(target) => {
                let text = local::message(d.event, &d.body);
                match local::send(target, &text, find_orca().as_deref(), retry.timeout) {
                    Ok(()) => (Ok(()), true),
                    Err(f) => (Err(f.reason), f.retry),
                }
            }
        };
        match result {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!(
                    "partimer: {}: {} attempt {} failed: {e}",
                    d.channel(),
                    d.event,
                    attempt + 1
                );
                last = e;
                if !again {
                    break;
                }
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests;
