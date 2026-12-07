//! Hour webhook: each time the running entry reaches another whole hour of worked time
//! (1, 2, 3 … hours; pauses do not count), the app POSTs
//! `{"event":"partimer.hour_reached","hours":N,"startedAt":"<entry start>"}` to a URL the
//! user pasted into the settings window.
//!
//! - The URL is a secret: it lives only in `webhook.json` in the data folder (readable by
//!   the user only), never in `data.json`, so backups, 轉出資料 and CSV exports never carry
//!   it. It is never logged or shown in full.
//! - Each hour of an entry is sent at most once, also across restarts (`lastSent` is kept in
//!   the same file). When several hours went by unseen (sleep, the app started late) only
//!   the newest is sent. A new entry starts again from hour 1.
//! - Hours are tracked even while no URL is set, so setting one never sends a backlog.
//! - Sending happens off the app's threads with a few retries; failures change nothing else.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::model::Id;

pub const FILE: &str = "webhook.json";
pub const EVENT: &str = "partimer.hour_reached";
const MAX_URL_LEN: usize = 2048;

/// The running entry's progress, as the hourly reminder counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HourMark {
    pub entry_id: Id,
    pub started_at: DateTime<Utc>,
    /// Whole hours of worked time, at least 1.
    pub hours: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sent {
    entry_id: Id,
    hours: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_sent: Option<Sent>,
}

/// One POST to make.
#[derive(Clone, PartialEq, Eq)]
pub struct Delivery {
    url: String,
    pub body: String,
    pub hours: i64,
}

// Never print the URL, not even in debug output.
impl std::fmt::Debug for Delivery {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Delivery")
            .field("url", &"<hidden>")
            .field("body", &self.body)
            .finish()
    }
}

pub fn payload(mark: &HourMark) -> String {
    serde_json::json!({
        "event": EVENT,
        "hours": mark.hours,
        "startedAt": mark.started_at.to_rfc3339_opts(SecondsFormat::Secs, true),
    })
    .to_string()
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

    /// Called every tick with the running entry's progress (`None` when nothing counts:
    /// idle, paused, under an hour). Returns the POST to make, at most once per entry and hour.
    pub fn on_tick(&mut self, mark: Option<&HourMark>) -> Option<Delivery> {
        let mark = mark.filter(|m| m.hours >= 1)?;
        let seen = self
            .stored
            .last_sent
            .as_ref()
            .is_some_and(|s| s.entry_id == mark.entry_id && s.hours >= mark.hours);
        if seen {
            return None;
        }
        self.stored.last_sent = Some(Sent {
            entry_id: mark.entry_id.clone(),
            hours: mark.hours,
        });
        let url = self.stored.url.clone()?;
        // Recorded before sending, so a crash or restart never sends this hour again.
        if let Err(e) = self.save() {
            eprintln!(
                "partimer: webhook: cannot record the sent hour: {}",
                e.kind()
            );
        }
        Some(Delivery {
            url,
            body: payload(mark),
            hours: mark.hours,
        })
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
fn post(d: &Delivery, timeout: Duration) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // A webhook answers itself; following a redirect could send the hour elsewhere.
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let response = agent
        .post(&d.url)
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

/// Deliver with retries (blocking). Returns the last failure when every attempt failed.
pub fn deliver(d: &Delivery, retry: &Retry) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..retry.attempts.max(1) {
        if attempt > 0 {
            let i = (attempt as usize - 1).min(retry.delays.len().saturating_sub(1));
            std::thread::sleep(retry.delays.get(i).copied().unwrap_or_default());
        }
        match post(d, retry.timeout) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!(
                    "partimer: webhook: hour {} attempt {} failed: {e}",
                    d.hours,
                    attempt + 1
                );
                last = e;
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests;
