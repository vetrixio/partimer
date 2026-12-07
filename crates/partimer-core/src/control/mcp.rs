//! `partimer mcp`: a Model Context Protocol server on stdin/stdout (JSON-RPC 2.0, one message
//! per line), so an assistant can use the timer as tools.
//!
//! Every tool is a command-line command: its arguments are turned into the same words
//! `partimer <command> …` takes, parsed by the same parser and answered by the same code
//! (running app, data folder, or read-only), so parameters, safety rules and replies are the
//! command line's. The tool result is the command line's `--json` reply.
//!
//! Nothing but protocol messages is ever written to stdout; diagnostics go to stderr. There
//! is deliberately no tool for the hour webhook's URL.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{Map, Value, json};

use super::VERSION;
use super::cli::{Context, answer, request_for};

/// Newest first; an unknown version asked for by a client gets the newest.
const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// How a tool's JSON arguments become command-line words.
#[derive(Clone, Copy)]
enum Kind {
    /// `--name=value`
    Text,
    /// `--name` when true
    Flag,
}

struct Param {
    /// Argument name in the tool's input.
    name: &'static str,
    /// The command-line option it becomes.
    option: &'static str,
    kind: Kind,
    description: &'static str,
}

struct Tool {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    read_only: bool,
    /// Calling it again with the same arguments changes nothing more.
    idempotent: bool,
    params: &'static [Param],
}

const fn text(name: &'static str, option: &'static str, description: &'static str) -> Param {
    Param {
        name,
        option,
        kind: Kind::Text,
        description,
    }
}

const fn flag(name: &'static str, option: &'static str, description: &'static str) -> Param {
    Param {
        name,
        option,
        kind: Kind::Flag,
        description,
    }
}

const PROJECT: &str = "專案：專案 id、「客戶/專案」或不重複的專案名稱";

const RANGE_PARAMS: &[Param] = &[
    flag("today", "--today", "只看今天"),
    flag("yesterday", "--yesterday", "只看昨天"),
    flag("week", "--week", "本週（週一到週日）"),
    flag("lastWeek", "--last-week", "上週"),
    text("date", "--date", "某一天，YYYY-MM-DD"),
    text("month", "--month", "某個月，YYYY-MM"),
    text("from", "--from", "開始日期 YYYY-MM-DD（沒給 to 就到今天）"),
    text("to", "--to", "結束日期 YYYY-MM-DD（要和 from 一起用）"),
    text("project", "--project", PROJECT),
    text("client", "--client", "客戶：客戶 id 或名稱"),
];

const RANGE_NOTE: &str = "日期範圍只能用一種（today、yesterday、week、lastWeek、date、month、from/to），都不給就是這個月。";

const TOOLS: &[Tool] = &[
    Tool {
        name: "status",
        title: "目前狀態",
        description: "目前是否在計時（計時中／暫停中／沒在計時）、哪個專案、已計時多久、今日總計（含計時中，和面板一樣以秒計），以及沒在計時時 start 會用的專案。",
        read_only: true,
        idempotent: true,
        params: &[],
    },
    Tool {
        name: "start",
        title: "開始計時",
        description: "開始計時，等同在面板選專案後按 START。已經在計時同一個專案時不會變更（result=alreadyRunning）。正在計時別的專案時會拒絕（error=conflict），要結束它並改記新專案必須明確給 switch=true。執行中的 app 是不支援指令的舊版本時會拒絕（error=unavailable），不做任何變更。",
        read_only: false,
        idempotent: false,
        params: &[
            text(
                "project",
                "--project",
                "專案：專案 id、「客戶/專案」或不重複的專案名稱；不給就用面板目前選的專案",
            ),
            text(
                "title",
                "--title",
                "標題；不給就用面板上的標題（新專案預設是它上次的標題）",
            ),
            text(
                "content",
                "--content",
                "內容；不給就用面板上的內容（包括還沒儲存的字）",
            ),
            flag(
                "switch",
                "--switch",
                "正在計時別的專案時，結束它並改記這個專案",
            ),
        ],
    },
    Tool {
        name: "stop",
        title: "停止計時",
        description: "停止計時，面板上還沒儲存的標題與內容會一起寫入（和系統匣「停止計時」相同）。沒在計時時不會變更（result=notRunning）。",
        read_only: false,
        idempotent: true,
        params: &[],
    },
    Tool {
        name: "pause",
        title: "暫停",
        description: "暫停計時。已經暫停或沒在計時時不會變更。",
        read_only: false,
        idempotent: true,
        params: &[],
    },
    Tool {
        name: "resume",
        title: "繼續",
        description: "繼續暫停中的計時。沒有暫停或沒在計時時不會變更。",
        read_only: false,
        idempotent: true,
        params: &[],
    },
    Tool {
        name: "records",
        title: "讀取紀錄",
        description: "紀錄清單（和紀錄視窗相同：依開始日期分組，新的在前；每筆含開始結束時間、時長、分鐘、標題、內容）。計時中的那筆會列出但不算進合計。",
        read_only: true,
        idempotent: true,
        params: RANGE_PARAMS,
    },
    Tool {
        name: "stats",
        title: "統計",
        description: "合計（和紀錄視窗相同算法：每筆先四捨五入到分鐘再加總，計時中的不算），並依專案、客戶、日期分開列；另附今日總計（含計時中）。",
        read_only: true,
        idempotent: true,
        params: RANGE_PARAMS,
    },
    Tool {
        name: "projects",
        title: "專案清單",
        description: "客戶與專案（id、名稱、「客戶/專案」標籤、是否封存）。封存的專案不能開始計時。",
        read_only: true,
        idempotent: true,
        params: &[flag("all", "--all", "包含已封存的專案")],
    },
];

fn tool_json(t: &Tool) -> Value {
    let mut props = Map::new();
    for p in t.params {
        let ty = match p.kind {
            Kind::Text => "string",
            Kind::Flag => "boolean",
        };
        props.insert(
            p.name.into(),
            json!({ "type": ty, "description": p.description }),
        );
    }
    let description = if std::ptr::eq(t.params, RANGE_PARAMS) {
        format!("{} {RANGE_NOTE}", t.description)
    } else {
        t.description.to_string()
    };
    json!({
        "name": t.name,
        "title": t.title,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": props,
            "additionalProperties": false,
        },
        "annotations": {
            "title": t.title,
            "readOnlyHint": t.read_only,
            "destructiveHint": false,
            "idempotentHint": t.idempotent,
            "openWorldHint": false,
        },
    })
}

/// The command-line words for a tool call, or why the arguments are wrong.
fn words(tool: &Tool, args: &Map<String, Value>) -> Result<Vec<String>, String> {
    let mut out = vec![tool.name.to_string()];
    for (key, value) in args {
        let p = tool
            .params
            .iter()
            .find(|p| p.name == key)
            .ok_or_else(|| format!("{} 沒有參數 {key}", tool.name))?;
        match (p.kind, value) {
            (_, Value::Null) => {}
            // `--opt=value` keeps values that start with "-" (e.g. "- 第一行") as values.
            (Kind::Text, Value::String(s)) => out.push(format!("{}={s}", p.option)),
            (Kind::Flag, Value::Bool(true)) => out.push(p.option.to_string()),
            (Kind::Flag, Value::Bool(false)) => {}
            (Kind::Text, _) => return Err(format!("{key} 要是字串")),
            (Kind::Flag, _) => return Err(format!("{key} 要是 true 或 false")),
        }
    }
    Ok(out)
}

fn call_tool(
    params: &Value,
    ctx: &Context,
    data_dir: &Option<PathBuf>,
) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((INVALID_PARAMS, "缺少工具名稱".to_string()))?;
    let tool = TOOLS
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| (INVALID_PARAMS, format!("沒有工具 {name}")))?;
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(m)) => m,
        Some(_) => return Err((INVALID_PARAMS, "arguments 要是物件".into())),
    };
    let reply = match words(tool, args).and_then(|w| request_for(&w, ctx)) {
        Ok(req) => answer(&req, data_dir.clone(), ctx),
        Err(message) => super::Reply::error(tool.name, super::ErrorKind::Usage, message),
    };
    let structured = serde_json::to_value(&reply).unwrap_or(Value::Null);
    let text = serde_json::to_string_pretty(&reply).unwrap_or_default();
    Ok(json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": !reply.ok,
    }))
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "partimer", "title": "打工人計時器", "version": VERSION },
        "instructions": "打工人計時器（partimer）的計時工具。開始／停止與 app 上按按鈕相同；app 開著時畫面會立即更新。重複開始、沒在計時就停止都不會變更任何東西；正在計時別的專案時 start 需要 switch=true。查詢工具不會寫入任何資料。",
    })
}

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

/// Answer one message; `None` for notifications (and for replies sent to us).
pub fn handle_message(line: &str, ctx: &Context, data_dir: &Option<PathBuf>) -> Option<Value> {
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, PARSE_ERROR, format!("parse error: {e}"))),
    };
    let Some(obj) = msg.as_object() else {
        return Some(error(
            Value::Null,
            INVALID_REQUEST,
            "not a JSON-RPC message",
        ));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // A response to something we never ask, or garbage with an id.
        return id.map(|id| error(id, INVALID_REQUEST, "missing method"));
    };
    let Some(id) = id else {
        return None; // notification (e.g. notifications/initialized)
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": TOOLS.iter().map(tool_json).collect::<Vec<_>>() })),
        "tools/call" => call_tool(&params, ctx, data_dir),
        "resources/list" => Ok(json!({ "resources": [] })),
        "prompts/list" => Ok(json!({ "prompts": [] })),
        other => Err((METHOD_NOT_FOUND, format!("method not found: {other}"))),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => error(id, code, message),
    })
}

/// Serve until stdin closes. Returns the exit code.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    ctx: &Context,
    data_dir: Option<PathBuf>,
) -> i32 {
    for line in input.lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("partimer mcp: cannot read stdin: {e}");
                return 1;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_message(&line, ctx, &data_dir) {
            let sent = writeln!(output, "{reply}").and_then(|_| output.flush());
            if let Err(e) = sent {
                eprintln!("partimer mcp: cannot write stdout: {e}");
                return 1;
            }
        }
    }
    0
}

#[cfg(test)]
mod tests;
