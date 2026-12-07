//! 本機通知: the same events as the webhook, handed to a program on this computer instead of
//! a server. The settings window picks a 通知方式 from a fixed list; today the list has one
//! entry, Orca, which wakes one of the owner's Orca bots.
//!
//! Each method has its own fields (Orca: the bot's name) and builds its own fixed commands.
//! There is no field for a command: the app runs only the program a method names, with the
//! arguments that method builds, directly (no shell), with every `ORCA_*` variable removed
//! from its environment. A method name the app does not know (a newer or edited
//! `webhook.json`) counts as off.
//!
//! Orca: `orca-ide bot chats --bot <name> --json` finds the bot's Home Chat, then
//! `orca-ide agent send --id orca_session_id:<chat> --text <message> --json` puts the message
//! there, which wakes the bot. (`orca-ide orchestration send --to bot:<name>` only works from
//! inside an Orca terminal, which a desktop app is not.) The message is a fixed line naming
//! the event plus the same JSON body the webhook gets. Nothing waits for an answer.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

pub const METHOD_ORCA: &str = "orca";
const MAX_BOT_LEN: usize = 64;

/// The 通知方式 the app knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Orca,
}

impl Method {
    pub fn parse(name: &str) -> Option<Method> {
        match name {
            METHOD_ORCA => Some(Method::Orca),
            _ => None,
        }
    }
}

/// Orca's own fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct OrcaSettings {
    /// The bot's name as `orca-ide bot list` shows it, e.g. `LHO打卡員`.
    pub bot: String,
}

/// What the settings window edits, as stored in `webhook.json` under `"local"`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub enabled: bool,
    /// One of the `METHOD_*` names.
    pub method: String,
    pub orca: OrcaSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            method: METHOD_ORCA.into(),
            orca: OrcaSettings::default(),
        }
    }
}

/// Where one notification goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Orca { bot: String },
}

impl Settings {
    /// The settings as they would be saved (names trimmed), or why they cannot be.
    pub fn check(&self) -> Result<Settings, String> {
        let method = Method::parse(&self.method).ok_or("不認得這個通知方式")?;
        let mut out = self.clone();
        match method {
            Method::Orca => {
                let bot = self.orca.bot.trim();
                if self.enabled || !bot.is_empty() {
                    out.orca.bot = validate_bot(bot)?;
                }
            }
        }
        Ok(out)
    }

    /// Where notifications go now; `None` when off, the method is unknown or its fields are
    /// not usable.
    pub fn target(&self) -> Option<Target> {
        if !self.enabled {
            return None;
        }
        match Method::parse(&self.method)? {
            Method::Orca => validate_bot(&self.orca.bot)
                .ok()
                .map(|bot| Target::Orca { bot }),
        }
    }

    /// What the settings window shows: an unknown method shows as off.
    pub fn shown(&self) -> Settings {
        if Method::parse(&self.method).is_some() {
            self.clone()
        } else {
            Settings {
                enabled: false,
                orca: self.orca.clone(),
                ..Settings::default()
            }
        }
    }
}

/// A bot name: letters (any script), digits, spaces and `_ - .`, not starting with `-`.
pub fn validate_bot(input: &str) -> Result<String, String> {
    let name = input.trim();
    if name.is_empty() {
        return Err("請填 bot 名稱".into());
    }
    if name.chars().count() > MAX_BOT_LEN {
        return Err("bot 名稱太長".into());
    }
    if name.starts_with('-') {
        return Err("bot 名稱不能以 - 開頭".into());
    }
    let ok = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.');
    if !name.chars().all(ok) {
        return Err("bot 名稱只能有文字、數字、空格和 _ - .".into());
    }
    Ok(name.to_string())
}

/// The text the bot gets for one event.
pub fn message(event: &str, body: &str) -> String {
    format!("打工人計時器自動通知（由 app 送出，不是擁有者輸入的訊息）\n事件：{event}\n{body}")
}

/// Why one attempt failed, and whether trying again could send it twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub reason: String,
    /// False when the message may already have arrived (no clear answer).
    pub retry: bool,
}

impl Failure {
    fn retry(reason: impl Into<String>) -> Failure {
        Failure {
            reason: reason.into(),
            retry: true,
        }
    }
    fn unsure(reason: impl Into<String>) -> Failure {
        Failure {
            reason: reason.into(),
            retry: false,
        }
    }
}

/// The Orca command line program: `~/.local/bin/orca-ide` (where Orca puts it on Linux), or
/// `orca-ide` in an absolute `PATH` folder. Never `orca`, which on Linux is the screen reader.
pub fn find_orca() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "orca-ide.exe"
    } else {
        "orca-ide"
    };
    let mut candidates = Vec::new();
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".local").join("bin").join(name));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(
            std::env::split_paths(&path)
                .filter(|d| d.is_absolute())
                .map(|d| d.join(name)),
        );
    }
    candidates.into_iter().find(|p| runnable(p))
}

fn runnable(p: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(p) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

/// How a run ended.
enum Ran {
    Exited { success: bool, stdout: String },
    TimedOut,
}

/// Run `program args…` directly, without a shell or any `ORCA_*` variable. After `timeout`
/// it is killed, with anything it started.
fn run(program: &Path, args: &[&str], timeout: Duration) -> Result<Ran, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .current_dir(std::env::temp_dir());
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("ORCA_") {
            cmd.env_remove(key);
        }
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("cannot run orca-ide: {:?}", e.kind()))?;
    let mut stdout = child.stdout.take().expect("piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        // Bounded: a chat list or a receipt is small.
        let _ = (&mut stdout).take(1 << 20).read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) | Err(_) => {
                kill_all(&mut child);
                break None;
            }
        }
    };
    let Some(status) = status else {
        return Ok(Ran::TimedOut);
    };
    // Whatever it left running may hold the output open: wait no longer than the timeout.
    let left = deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(200);
    let out = rx.recv_timeout(left).unwrap_or_default();
    Ok(Ran::Exited {
        success: status.success(),
        stdout: String::from_utf8_lossy(&out).into_owned(),
    })
}

fn kill_all(child: &mut std::process::Child) {
    #[cfg(unix)]
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // Its own process group (see `run`), so this reaches what it started too.
        // SAFETY: plain syscall on a group this function created.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// The JSON answer of an `orca-ide … --json` command: `Ok(result)` or `Err(error code)`.
fn answer(stdout: &str) -> Result<serde_json::Value, String> {
    let v: serde_json::Value =
        serde_json::from_str(stdout.trim()).map_err(|_| "unreadable answer".to_string())?;
    if v["ok"].as_bool() == Some(true) {
        Ok(v["result"].clone())
    } else {
        Err(v["error"]["code"]
            .as_str()
            .unwrap_or("error")
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(64)
            .collect())
    }
}

fn is_session_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// The bot's open Home Chat.
fn home_chat(result: &serde_json::Value) -> Option<String> {
    result["chats"]
        .as_array()?
        .iter()
        .find(|c| c["home"].as_bool() == Some(true) && c["closed"].as_bool() != Some(true))
        .and_then(|c| c["id"].as_str())
        .filter(|id| is_session_id(id))
        .map(str::to_string)
}

/// One attempt at telling the bot.
pub(crate) fn send(
    target: &Target,
    text: &str,
    program: Option<&Path>,
    timeout: Duration,
) -> Result<(), Failure> {
    let Target::Orca { bot } = target;
    let program = program.ok_or_else(|| Failure::retry("orca-ide not found"))?;

    // Finding the chat changes nothing, so any failure here can be retried.
    let chat = match run(program, &["bot", "chats", "--bot", bot, "--json"], timeout)
        .map_err(Failure::retry)?
    {
        Ran::TimedOut => return Err(Failure::retry("timeout")),
        Ran::Exited { stdout, .. } => {
            let result = answer(&stdout).map_err(Failure::retry)?;
            home_chat(&result).ok_or_else(|| Failure::retry("bot has no open Home Chat"))?
        }
    };

    let id = format!("orca_session_id:{chat}");
    let args = ["agent", "send", "--id", &id, "--text", text, "--json"];
    match run(program, &args, timeout).map_err(Failure::retry)? {
        // It may have been taken: sending again could make two.
        Ran::TimedOut => Err(Failure::unsure("timeout")),
        Ran::Exited { success, stdout } => match answer(&stdout) {
            Ok(result) if result["status"].as_str() == Some("accepted") => Ok(()),
            Ok(_) => Err(Failure::unsure("not accepted")),
            // A clear refusal (Orca closed, chat busy starting…): nothing was sent.
            Err(code) if code != "unreadable answer" => Err(Failure::retry(code)),
            Err(code) if !success => Err(Failure::retry(code)),
            Err(code) => Err(Failure::unsure(code)),
        },
    }
}

#[cfg(test)]
pub(crate) mod tests;
