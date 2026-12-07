//! `partimer <command>`: argument parsing, choosing who answers (the running app, or the
//! data folder directly), and printing the reply as text or JSON.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Duration as Days, Months, NaiveDate, Utc};

use super::endpoint::{self, ClientError, InstanceLock};
use super::readonly::ReadOnlyFs;
use super::{
    ErrorKind, Mode, RangeArgs, RecordView, Reply, Request, Source, StatsReport, StatusView,
    VERSION, handle, procs,
};
use crate::session::Session;
use crate::storage::{Paths, RealFs};
use crate::views::{NoticeKind, TimerStatus};
use crate::zone::{LocalZone, SystemZone, local_date};

const COMMANDS: [&str; 8] = [
    "status", "start", "stop", "pause", "resume", "records", "stats", "projects",
];

/// Whether `partimer <arg> …` is a command-line call rather than starting the app.
pub fn is_cli_command(arg: &str) -> bool {
    COMMANDS.contains(&arg) || matches!(arg, "mcp" | "help" | "--help" | "-h" | "--version" | "-V")
}

/// What the command line depends on, so tests can run it against a temporary folder.
pub struct Context {
    /// The app's data folder (`None` when the system has none).
    pub default_dir: Option<PathBuf>,
    pub zone: Box<dyn Fn() -> Box<dyn LocalZone>>,
    pub now: Box<dyn Fn() -> DateTime<Utc>>,
    /// Process ids of a running app that cannot take commands (see `procs`).
    pub legacy_app: Box<dyn Fn() -> Vec<u32>>,
    /// How long to keep trying an app that holds the lock but does not answer yet (starting).
    pub app_wait: Duration,
    /// Told to the app with each request (the webhook's started/stopped events carry it).
    pub source: Source,
}

impl Context {
    pub fn system() -> Context {
        Context {
            default_dir: crate::storage::default_dir(),
            zone: Box::new(|| Box::new(SystemZone)),
            now: Box::new(Utc::now),
            legacy_app: Box::new(|| procs::other_app_processes(is_cli_command)),
            app_wait: Duration::from_secs(5),
            source: Source::Cli,
        }
    }
}

/// Entry point for `partimer <command> …`; returns the exit code.
pub fn main(args: Vec<String>) -> i32 {
    let mut out = std::io::stdout().lock();
    let mut err = std::io::stderr().lock();
    if args.first().is_some_and(|a| a == "mcp") {
        return mcp_main(&args[1..], &mut err);
    }
    run(args, &Context::system(), &mut out, &mut err)
}

/// `partimer mcp [--data-dir <folder>]`: an MCP server on stdin/stdout until stdin closes.
fn mcp_main(args: &[String], err: &mut dyn Write) -> i32 {
    let mut rest = Args {
        items: args.to_vec(),
    };
    let data_dir = match rest
        .value(&["--data-dir"])
        .and_then(|d| rest.finish(0).map(|_| d))
    {
        Ok(d) => d.map(PathBuf::from),
        Err(e) => {
            let _ = writeln!(err, "錯誤：{e}（用法：partimer mcp [--data-dir <資料夾>]）");
            return ErrorKind::Usage.exit_code();
        }
    };
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    let ctx = Context {
        source: Source::Mcp,
        ..Context::system()
    };
    super::mcp::serve(stdin, stdout, &ctx, data_dir)
}

/// Parse the words of one command (as typed after `partimer`) into a request. Shared by the
/// command line and the MCP tools, so both accept exactly the same options.
pub(super) fn request_for(args: &[String], ctx: &Context) -> Result<Request, String> {
    match parse(args, ctx)?.action {
        Action::Request(req) => Ok(req),
        Action::Help | Action::Version => Err("不是查詢或計時指令".into()),
    }
}

/// Answer a request the way the command line does (running app, data folder, or read-only).
pub(super) fn answer(req: &Request, data_dir: Option<PathBuf>, ctx: &Context) -> Reply {
    match data_dir.or_else(|| ctx.default_dir.clone()) {
        Some(dir) => execute(req, &dir, ctx, 0),
        None => Reply::error(
            req.name(),
            ErrorKind::Failed,
            "找不到系統的應用程式資料夾，請用 --data-dir 指定資料夾",
        ),
    }
}

pub fn run(args: Vec<String>, ctx: &Context, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let json = args.iter().any(|a| a == "--json");
    let parsed = match parse(&args, ctx) {
        Ok(p) => p,
        Err(message) => {
            let cmd = args.first().map_or("", String::as_str);
            let mut reply = Reply::error(cmd, ErrorKind::Usage, message);
            if !json {
                reply.message.push_str("\n（partimer help 可以看用法）");
            }
            return print(&reply, json, out, err);
        }
    };
    match parsed.action {
        Action::Help => {
            let _ = out.write_all(HELP.as_bytes());
            0
        }
        Action::Version => {
            let _ = writeln!(out, "partimer {VERSION}");
            0
        }
        Action::Request(req) => {
            let reply = answer(&req, parsed.data_dir, ctx);
            print(&reply, json, out, err)
        }
    }
}

// ---- parsing ----

enum Action {
    Help,
    Version,
    Request(Request),
}

struct Parsed {
    data_dir: Option<PathBuf>,
    action: Action,
}

/// Remaining arguments of one command; options may come in any order, `--opt value` or
/// `--opt=value`.
struct Args {
    items: Vec<String>,
}

impl Args {
    fn flag(&mut self, names: &[&str]) -> bool {
        let before = self.items.len();
        self.items.retain(|a| !names.contains(&a.as_str()));
        self.items.len() != before
    }

    fn value(&mut self, names: &[&str]) -> Result<Option<String>, String> {
        let mut found = None;
        let mut i = 0;
        while i < self.items.len() {
            let a = self.items[i].clone();
            let inline = names.iter().find_map(|n| {
                a.strip_prefix(n)
                    .and_then(|rest| rest.strip_prefix('='))
                    .map(str::to_string)
            });
            if let Some(v) = inline {
                self.items.remove(i);
                found = Some(v);
                continue;
            }
            if names.contains(&a.as_str()) {
                if i + 1 >= self.items.len() {
                    return Err(format!("{a} 後面要接值"));
                }
                let v = self.items.remove(i + 1);
                self.items.remove(i);
                found = Some(v);
                continue;
            }
            i += 1;
        }
        Ok(found)
    }

    /// Fails on anything left over.
    fn finish(self, positional_ok: usize) -> Result<Vec<String>, String> {
        let (opts, pos): (Vec<String>, Vec<String>) =
            self.items.into_iter().partition(|a| a.starts_with('-'));
        if let Some(o) = opts.first() {
            return Err(format!("不認得的選項 {o}"));
        }
        if pos.len() > positional_ok {
            return Err(format!("多出來的參數：{}", pos[positional_ok..].join(" ")));
        }
        Ok(pos)
    }
}

fn parse(args: &[String], ctx: &Context) -> Result<Parsed, String> {
    let mut rest = Args {
        items: args.to_vec(),
    };
    rest.flag(&["--json"]);
    let data_dir = rest.value(&["--data-dir"])?.map(PathBuf::from);
    if rest.items.is_empty() {
        return Err("請指定指令".into());
    }
    let cmd = rest.items.remove(0);
    let action = match cmd.as_str() {
        "help" | "--help" | "-h" => {
            rest.finish(0)?;
            Action::Help
        }
        "--version" | "-V" => {
            rest.finish(0)?;
            Action::Version
        }
        "status" | "stop" | "pause" | "resume" => {
            rest.finish(0)?;
            Action::Request(match cmd.as_str() {
                "status" => Request::Status,
                "stop" => Request::Stop,
                "pause" => Request::Pause,
                _ => Request::Resume,
            })
        }
        "start" => {
            let project_opt = rest.value(&["--project", "-p"])?;
            let title = rest.value(&["--title", "-t"])?;
            let content = rest.value(&["--content", "-c"])?;
            let switch = rest.flag(&["--switch"]);
            let pos = rest.finish(1)?;
            let project = match (project_opt, pos.into_iter().next()) {
                (Some(_), Some(_)) => return Err("專案只能指定一次".into()),
                (a, b) => a.or(b),
            };
            Action::Request(Request::Start {
                project,
                title,
                content,
                switch,
            })
        }
        "records" | "stats" => {
            let range = range_args(&mut rest, ctx)?;
            rest.finish(0)?;
            Action::Request(if cmd == "records" {
                Request::Records(range)
            } else {
                Request::Stats(range)
            })
        }
        "projects" => {
            let all = rest.flag(&["--all", "-a"]);
            rest.finish(0)?;
            Action::Request(Request::Projects { all })
        }
        other => return Err(format!("不認得的指令 {other}")),
    };
    Ok(Parsed { data_dir, action })
}

fn date_arg(s: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| format!("日期要寫成 YYYY-MM-DD：{s}"))
}

fn month_span(year: i32, month: u32) -> Option<(NaiveDate, NaiveDate)> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let last = first.checked_add_months(Months::new(1))?.pred_opt()?;
    Some((first, last))
}

fn range_args(a: &mut Args, ctx: &Context) -> Result<RangeArgs, String> {
    let today = local_date((ctx.zone)().as_ref(), (ctx.now)());
    let project = a.value(&["--project", "-p"])?;
    let client = a.value(&["--client"])?;
    let from = a.value(&["--from"])?;
    let to = a.value(&["--to"])?;
    let date = a.value(&["--date"])?;
    let month = a.value(&["--month"])?;
    let today_flag = a.flag(&["--today"]);
    let yesterday = a.flag(&["--yesterday"]);
    let week = a.flag(&["--week"]);
    let last_week = a.flag(&["--last-week"]);
    let chosen = [
        from.is_some() || to.is_some(),
        date.is_some(),
        month.is_some(),
        today_flag,
        yesterday,
        week,
        last_week,
    ]
    .iter()
    .filter(|b| **b)
    .count();
    if chosen > 1 {
        return Err(
            "日期範圍只能用一種：--from/--to、--date、--month、--today、--yesterday、--week、--last-week"
                .into(),
        );
    }
    let monday = today - Days::days(today.weekday().num_days_from_monday() as i64);
    let (from, to) = if let Some(d) = date {
        let d = date_arg(&d)?;
        (d, d)
    } else if today_flag {
        (today, today)
    } else if yesterday {
        let d = today - Days::days(1);
        (d, d)
    } else if week {
        (monday, monday + Days::days(6))
    } else if last_week {
        (monday - Days::days(7), monday - Days::days(1))
    } else if let Some(m) = month {
        let bad = || format!("月份要寫成 YYYY-MM：{m}");
        let (y, mo) = m.split_once('-').ok_or_else(bad)?;
        let (y, mo) = (
            y.parse::<i32>().map_err(|_| bad())?,
            mo.parse::<u32>().map_err(|_| bad())?,
        );
        month_span(y, mo).ok_or_else(bad)?
    } else if from.is_some() || to.is_some() {
        let Some(from) = from else {
            return Err("用 --to 時也要給 --from".into());
        };
        let from = date_arg(&from)?;
        let to = to.as_deref().map(date_arg).transpose()?.unwrap_or(today);
        (from, to)
    } else {
        month_span(today.year(), today.month()).ok_or("無法計算這個月的範圍")?
    };
    if from > to {
        return Err(format!("開始日期 {from} 晚於結束日期 {to}"));
    }
    Ok(RangeArgs {
        from,
        to,
        client,
        project,
    })
}

// ---- answering ----

const LEGACY_WRITE: &str = "正在執行的 app 無法接受指令（通常是不支援指令控制的舊版本，例如升級後還沒重開），為避免和它互相覆寫資料，沒有變更。請從系統匣選單按「結束」再重新打開 app，或結束 app 後再下指令。";
const LEGACY_READ: &str = "正在執行的 app 無法接受指令（通常是舊版本）：結果是直接讀資料檔得到的，面板上還沒儲存的標題與內容不包含在內。";

fn execute(req: &Request, dir: &Path, ctx: &Context, depth: u8) -> Reply {
    if endpoint::is_locked(dir) {
        return via_app(req, dir, ctx, depth);
    }
    // An app from before command-line control only ever uses the default folder.
    let legacy = ctx.default_dir.as_deref() == Some(dir) && {
        let pids = (ctx.legacy_app)();
        !pids.is_empty()
    };
    if !req.mutates() {
        let mut reply = read_only(req, dir, ctx);
        reply.mode = Some(if legacy { Mode::ReadOnly } else { Mode::Direct });
        if legacy {
            reply.warnings.push(LEGACY_READ.into());
        }
        return reply;
    }
    if legacy {
        let mut reply = Reply::error(req.name(), ErrorKind::Unavailable, LEGACY_WRITE);
        reply.mode = Some(Mode::ReadOnly);
        return reply;
    }
    match InstanceLock::try_acquire(dir) {
        Ok(Some(lock)) => {
            let reply = direct(req, dir, ctx);
            drop(lock);
            reply
        }
        // The app started just now.
        Ok(None) => via_app(req, dir, ctx, depth),
        Err(e) => Reply::error(
            req.name(),
            ErrorKind::Failed,
            format!("無法使用資料夾 {}：{e}", dir.display()),
        ),
    }
}

fn via_app(req: &Request, dir: &Path, ctx: &Context, depth: u8) -> Reply {
    let deadline = Instant::now() + ctx.app_wait;
    loop {
        match endpoint::send(dir, req, ctx.source) {
            Ok((mut reply, ep)) => {
                reply.mode = Some(Mode::App);
                reply.app_version = Some(ep.version);
                return reply;
            }
            Err(ClientError::Failed(e)) => {
                let mut reply = Reply::error(
                    req.name(),
                    ErrorKind::Unavailable,
                    format!(
                        "app 沒有正常回應（{e}）。指令可能已經執行，請用 partimer status 確認。"
                    ),
                );
                reply.mode = Some(Mode::App);
                return reply;
            }
            Err(ClientError::Unreachable(_)) => {
                // Only a command line held the lock (it is done now): answer directly.
                if !endpoint::is_locked(dir) && depth < 3 {
                    return execute(req, dir, ctx, depth + 1);
                }
                if Instant::now() >= deadline {
                    let mut reply = Reply::error(
                        req.name(),
                        ErrorKind::Unavailable,
                        "app 正在執行，但連不上它（可能正在啟動），沒有變更。請稍後再試。",
                    );
                    reply.mode = Some(Mode::App);
                    return reply;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Reading never writes: the session sits on a file system that refuses every write.
fn read_only(req: &Request, dir: &Path, ctx: &Context) -> Reply {
    let now = (ctx.now)();
    let mut s = Session::open(
        ReadOnlyFs(RealFs),
        Paths {
            dir: dir.to_path_buf(),
        },
        (ctx.zone)(),
        now,
    );
    let mut reply = handle(&mut s, req, now);
    // A read-only session cannot save; that is not a problem worth reporting.
    if let Some(st) = &mut reply.status {
        st.notices.retain(|n| n.kind != NoticeKind::SaveError);
    }
    if !dir.join("data.json").exists() {
        reply.warnings.push(format!(
            "{} 裡沒有 data.json（app 可能還沒用過，或資料夾不對）",
            dir.display()
        ));
    }
    reply
}

/// The app is not running and the lock is held: change the data folder with the app's own
/// session (load, daily backup, activity log, atomic save).
fn direct(req: &Request, dir: &Path, ctx: &Context) -> Reply {
    let now = (ctx.now)();
    let mut s = Session::open(
        RealFs,
        Paths {
            dir: dir.to_path_buf(),
        },
        (ctx.zone)(),
        now,
    );
    let mut reply = handle(&mut s, req, now);
    reply.mode = Some(Mode::Direct);
    if reply.changed && !s.saved() {
        let why = s
            .notices()
            .iter()
            .find(|n| n.kind == NoticeKind::SaveError)
            .map(|n| n.message.clone())
            .unwrap_or_default();
        let mut failed = Reply::error(
            req.name(),
            ErrorKind::Failed,
            format!("存檔失敗，變更沒有寫入資料檔。{why}"),
        );
        failed.mode = Some(Mode::Direct);
        return failed;
    }
    reply
}

// ---- output ----

fn print(reply: &Reply, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if json {
        let text = serde_json::to_string_pretty(reply).unwrap_or_else(|e| {
            format!("{{\"ok\":false,\"error\":\"failed\",\"message\":\"{e}\"}}")
        });
        let _ = writeln!(out, "{text}");
    } else if reply.ok {
        let _ = out.write_all(text(reply).as_bytes());
        for w in &reply.warnings {
            let _ = writeln!(err, "注意：{w}");
        }
    } else {
        for w in &reply.warnings {
            let _ = writeln!(err, "注意：{w}");
        }
        let _ = writeln!(err, "錯誤：{}", reply.message);
    }
    reply.exit_code()
}

fn entry_line(r: &RecordView) -> String {
    let e = &r.entry;
    let end = match (e.status, &e.end_hhmm) {
        (TimerStatus::Running, _) => "計時中".to_string(),
        (TimerStatus::Paused, _) => "暫停中".to_string(),
        (_, Some(t)) => t.clone(),
        (_, None) => String::new(),
    };
    let mut line = format!(
        "{}–{}  {}  {}/{}",
        e.start_hhmm, end, r.duration, e.client_name, e.project_name
    );
    if !e.title.is_empty() {
        line.push_str(&format!("  {}", e.title));
    }
    line
}

fn status_text(st: &StatusView, out: &mut String) {
    if let Some(r) = &st.running {
        let e = &r.entry;
        let state = if st.status == TimerStatus::Paused {
            "暫停中"
        } else {
            "計時中"
        };
        out.push_str(&format!(
            "{state}：{}/{}（已計時 {}）\n",
            e.client_name, e.project_name, st.elapsed
        ));
        out.push_str(&format!("  開始：{} {}\n", e.date, e.start_hhmm));
        if !e.title.is_empty() {
            out.push_str(&format!("  標題：{}\n", e.title));
        }
        if !e.content.is_empty() {
            out.push_str("  內容：\n");
            for line in e.content.lines() {
                out.push_str(&format!("    {line}\n"));
            }
        }
        if !st.draft_saved {
            out.push_str("  （面板上有還沒儲存的標題或內容）\n");
        }
    } else {
        out.push_str("沒有在計時\n");
        if let Some(p) = &st.selected_project {
            out.push_str(&format!("  START 會記在：{}\n", p.label));
        }
    }
    out.push_str(&format!(
        "今日總計：{}（{} 筆）\n",
        st.today.total, st.today.count
    ));
    for n in &st.notices {
        out.push_str(&format!("面板提示：{}\n", n.message));
    }
}

fn stats_text(s: &StatsReport, out: &mut String) {
    if !s.per_project.is_empty() {
        out.push_str("依專案：\n");
        for p in &s.per_project {
            out.push_str(&format!("  {}  {}（{} 小時）\n", p.label, p.hm, p.hours));
        }
        out.push_str("依客戶：\n");
        for c in &s.per_client {
            out.push_str(&format!("  {}  {}（{} 小時）\n", c.name, c.hm, c.hours));
        }
        out.push_str("依日期：\n");
        for d in s.per_day.iter().filter(|d| d.count > 0) {
            out.push_str(&format!(
                "  {} {}  {}（{} 小時，{} 筆）\n",
                d.date, d.weekday, d.hm, d.hours, d.count
            ));
        }
    }
    if let Some(r) = &s.running {
        out.push_str(&format!("不計入合計（還在計時）：{}\n", entry_line(r)));
    }
    out.push_str(&format!(
        "今日總計（{}，含計時中）：{}\n",
        s.today.date, s.today.total
    ));
}

fn text(reply: &Reply) -> String {
    let mut out = String::new();
    out.push_str(&reply.message);
    out.push('\n');
    match reply.command.as_str() {
        "status" => {
            if let Some(st) = &reply.status {
                out.clear();
                status_text(st, &mut out);
            }
        }
        "records" => {
            if let Some(r) = &reply.records {
                for d in &r.days {
                    out.push_str(&format!("\n{} {}  {}\n", d.date, d.weekday, d.total_hm));
                    for e in &d.entries {
                        out.push_str(&format!("  {}\n", entry_line(e)));
                    }
                }
            }
        }
        "stats" => {
            if let Some(s) = &reply.stats {
                stats_text(s, &mut out);
            }
        }
        "projects" => {
            if let Some(list) = &reply.projects {
                for p in list {
                    let archived = if p.archived { "（已封存）" } else { "" };
                    out.push_str(&format!("  {}{archived}  id={}\n", p.label, p.id));
                }
            }
        }
        _ => {}
    }
    if reply.command == "status" {
        out.push_str(&match (reply.mode, &reply.app_version) {
            (Some(Mode::App), Some(v)) => format!("來源：執行中的 app（{v}）\n"),
            (Some(Mode::App), None) => "來源：執行中的 app\n".to_string(),
            (Some(Mode::ReadOnly), _) => "來源：資料檔（唯讀）\n".to_string(),
            _ => "來源：資料檔（app 沒有在執行）\n".to_string(),
        });
    }
    out
}

const HELP: &str = "\
用法：partimer <指令> [選項] [--json] [--data-dir <資料夾>]

不帶指令執行 partimer 是打開 app（已經開著就叫出打卡面板）。

計時
  status                         目前狀態與今日總計
  start [專案] [選項]            開始計時（等同在面板選專案後按 START）
      -p, --project <專案>       專案 id、「客戶/專案」或不重複的專案名稱；不給就用面板目前選的專案
      -t, --title <標題>         不給就用面板上的標題（新專案預設是上次的標題）
      -c, --content <內容>       不給就用面板上的內容
      --switch                   正在計時別的專案時，結束它並改記這個專案
  stop                           停止計時（面板上還沒儲存的文字會一起寫入）
  pause / resume                 暫停 / 繼續

查詢
  records [範圍] [篩選]          紀錄清單（新的日期在前）
  stats [範圍] [篩選]            合計：依專案、客戶、日期
      範圍（擇一，預設這個月）：--today、--yesterday、--week、--last-week、
            --date YYYY-MM-DD、--month YYYY-MM、--from YYYY-MM-DD [--to YYYY-MM-DD]
      篩選：-p, --project <專案>、--client <客戶>
  projects [--all]               專案清單（--all 含已封存）

給 AI bot
  mcp [--data-dir <資料夾>]      在標準輸入／輸出執行 MCP server（工具和上面的指令相同）

其他
  --json                         輸出 JSON（失敗時也是）
  --data-dir <資料夾>            使用別的資料夾（預設是 app 的資料夾）
  help、--version

app 正在執行時，指令交給 app 執行，畫面立即更新；app 沒在執行時，直接讀寫資料檔。
已經是要求的狀態（例如重複 start、沒在計時就 stop）時不會變更，結束碼仍是 0。

結束碼：0 成功（含沒有變更）、1 失敗、2 用法錯誤、3 正在計時別的專案（沒加 --switch）、
        4 執行中的 app 無法接受指令（舊版本或沒有回應）
";

#[cfg(test)]
mod tests;
