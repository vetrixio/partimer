use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};

use super::*;
use crate::model::{Client, Data, Project, parse_data, to_json};
use crate::testutil::{tz, utc};

const T0: &str = "2026-10-06T01:00:00Z";

fn ctx_at(now: DateTime<Utc>) -> Context {
    Context {
        default_dir: None,
        zone: Box::new(|| tz("Asia/Taipei")),
        now: Box::new(move || now),
        legacy_app: Box::new(Vec::new),
        source: crate::control::Source::Cli,
        app_wait: Duration::from_millis(200),
    }
}

fn seeded_dir() -> tempfile::TempDir {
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
    d.settings.last_project_id = Some("p1".into());
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("data.json"), to_json(&d)).unwrap();
    dir
}

fn send(ctx: &Context, dir: &Path, msg: Value) -> Option<Value> {
    handle_message(&msg.to_string(), ctx, &Some(dir.to_path_buf()))
}

fn call(ctx: &Context, dir: &Path, name: &str, args: Value) -> Value {
    let reply = send(
        ctx,
        dir,
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":name,"arguments":args}}),
    )
    .unwrap();
    assert_eq!(reply["id"], 7);
    reply["result"].clone()
}

#[test]
fn initialize_negotiates_the_protocol_version() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    let r = send(&ctx, dir.path(), json!({"jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}))
    .unwrap();
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(r["result"]["serverInfo"]["name"], "partimer");
    assert_eq!(r["result"]["serverInfo"]["version"], VERSION);
    assert!(r["result"]["capabilities"]["tools"].is_object());
    let r = send(
        &ctx,
        dir.path(),
        json!({"jsonrpc":"2.0","id":2,"method":"initialize",
        "params":{"protocolVersion":"1999-01-01"}}),
    )
    .unwrap();
    assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
}

#[test]
fn notifications_get_no_answer_and_unknown_methods_an_error() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    assert!(
        send(
            &ctx,
            dir.path(),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .is_none()
    );
    let r = send(
        &ctx,
        dir.path(),
        json!({"jsonrpc":"2.0","id":"x","method":"nope"}),
    )
    .unwrap();
    assert_eq!(r["id"], "x");
    assert_eq!(r["error"]["code"], METHOD_NOT_FOUND);
    let r = handle_message("{not json", &ctx, &None).unwrap();
    assert_eq!(r["error"]["code"], PARSE_ERROR);
    assert_eq!(r["id"], Value::Null);
    let r = send(
        &ctx,
        dir.path(),
        json!({"jsonrpc":"2.0","id":3,"method":"ping"}),
    )
    .unwrap();
    assert_eq!(r["result"], json!({}));
}

#[test]
fn tools_are_the_commands_with_read_only_queries_and_nothing_about_notifications() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    let r = send(
        &ctx,
        dir.path(),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
    )
    .unwrap();
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "status", "start", "stop", "pause", "resume", "records", "stats", "projects"
        ]
    );
    for t in tools {
        let name = t["name"].as_str().unwrap();
        let read_only = matches!(name, "status" | "records" | "stats" | "projects");
        assert_eq!(t["annotations"]["readOnlyHint"], read_only, "{name}");
        assert_eq!(t["annotations"]["destructiveHint"], false);
        assert_eq!(t["inputSchema"]["type"], "object");
        assert_eq!(t["inputSchema"]["additionalProperties"], false);
    }
    let all = r.to_string().to_lowercase();
    for word in ["webhook", "url", "orca", "notify", "通知", "bot"] {
        assert!(!all.contains(word), "{word}: {all}");
    }
}

#[test]
fn every_parameter_is_an_option_the_command_line_accepts() {
    let ctx = ctx_at(utc(T0));
    for t in TOOLS {
        for p in t.params {
            let mut w = vec![t.name.to_string()];
            if p.name == "to" {
                w.push("--from=2026-10-01".into());
            }
            w.push(match p.kind {
                Kind::Text => format!("{}={}", p.option, sample(p.name)),
                Kind::Flag => p.option.to_string(),
            });
            assert!(request_for(&w, &ctx).is_ok(), "{w:?}");
        }
    }
}

fn sample(name: &str) -> &'static str {
    match name {
        "date" | "from" | "to" => "2026-10-01",
        "month" => "2026-10",
        _ => "x",
    }
}

#[test]
fn start_status_stop_through_tools_match_the_command_line() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    let r = call(
        &ctx,
        dir.path(),
        "start",
        json!({"project":"設計","content":"- 第一行"}),
    );
    assert_eq!(r["isError"], false, "{r}");
    let s = &r["structuredContent"];
    assert_eq!(s["result"], "started");
    assert_eq!(s["mode"], "direct");
    assert_eq!(
        s["entry"]["content"], "- 第一行",
        "a value starting with - stays a value"
    );
    // The text block is the same reply as JSON.
    let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&text, s);
    // Same as `partimer status --json`.
    let tool = call(&ctx, dir.path(), "status", json!({}))["structuredContent"].clone();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let a = vec![
        "status".to_string(),
        "--json".into(),
        "--data-dir".into(),
        dir.path().display().to_string(),
    ];
    super::super::cli::run(a, &ctx, &mut out, &mut err);
    let cli: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(tool, cli);

    let again = call(&ctx, dir.path(), "start", json!({"project":"設計"}));
    assert_eq!(again["isError"], false);
    assert_eq!(again["structuredContent"]["result"], "alreadyRunning");
    let conflict = call(&ctx, dir.path(), "start", json!({"project":"官網改版"}));
    assert_eq!(conflict["isError"], true);
    assert_eq!(conflict["structuredContent"]["error"], "conflict");
    let switched = call(
        &ctx,
        dir.path(),
        "start",
        json!({"project":"官網改版","switch":true}),
    );
    assert_eq!(switched["structuredContent"]["result"], "switched");
    let stop = call(&ctx, dir.path(), "stop", json!({}));
    assert_eq!(stop["structuredContent"]["result"], "stopped");
    let d = parse_data(&std::fs::read(dir.path().join("data.json")).unwrap()).unwrap();
    assert_eq!(d.entries.len(), 2);
    assert!(d.entries.iter().all(|e| e.end.is_some()));
}

#[test]
fn bad_arguments_are_tool_errors_and_change_nothing() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    let before = std::fs::read(dir.path().join("data.json")).unwrap();
    for (name, args) in [
        ("start", json!({"project": 3})),
        ("start", json!({"switch": "yes"})),
        ("start", json!({"url": "https://x"})),
        ("records", json!({"today": true, "week": true})),
        ("stats", json!({"from": "2026/10/01"})),
    ] {
        let r = call(&ctx, dir.path(), name, args.clone());
        assert_eq!(r["isError"], true, "{name} {args}");
        assert_eq!(r["structuredContent"]["error"], "usage", "{name} {args}");
    }
    let r = send(
        &ctx,
        dir.path(),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"set_webhook","arguments":{}}}),
    )
    .unwrap();
    assert_eq!(r["error"]["code"], INVALID_PARAMS);
    assert_eq!(std::fs::read(dir.path().join("data.json")).unwrap(), before);
}

#[test]
fn old_app_running_refuses_tool_changes() {
    let dir = seeded_dir();
    let ctx = Context {
        default_dir: Some(dir.path().to_path_buf()),
        legacy_app: Box::new(|| vec![4242]),
        ..ctx_at(utc(T0))
    };
    let r = call(&ctx, dir.path(), "start", json!({}));
    assert_eq!(r["isError"], true);
    assert_eq!(r["structuredContent"]["error"], "unavailable");
    let r = call(&ctx, dir.path(), "records", json!({"today": true}));
    assert_eq!(r["isError"], false);
    assert_eq!(r["structuredContent"]["mode"], "readOnly");
}

#[test]
fn serve_writes_one_json_line_per_request_and_nothing_else() {
    let dir = seeded_dir();
    let ctx = ctx_at(utc(T0));
    let input = [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"projects","arguments":{}}}),
    ]
    .iter()
    .map(|m| m.to_string())
    .collect::<Vec<_>>()
    .join("\n");
    let mut out = Vec::new();
    let code = serve(
        input.as_bytes(),
        &mut out,
        &ctx,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(code, 0);
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).expect("every stdout line is JSON"))
        .collect();
    let ids: Vec<i64> = lines.iter().map(|l| l["id"].as_i64().unwrap()).collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(
        lines[2]["result"]["structuredContent"]["projects"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn a_running_app_is_told_the_request_came_from_mcp() {
    use crate::control::endpoint::{InstanceLock, Server};
    use std::sync::{Arc, Mutex};
    let dir = seeded_dir();
    let _lock = InstanceLock::try_acquire(dir.path()).unwrap().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let server = Server::start(dir.path(), move |req, source| {
        s.lock().unwrap().push(source);
        crate::control::Reply::error(req.name(), crate::control::ErrorKind::Failed, "test")
    })
    .unwrap();
    let ctx = Context {
        source: crate::control::Source::Mcp,
        ..ctx_at(utc(T0))
    };
    let r = call(&ctx, dir.path(), "status", json!({}));
    assert_eq!(r["structuredContent"]["mode"], "app");
    assert_eq!(*seen.lock().unwrap(), [crate::control::Source::Mcp]);
    server.remove_endpoint();
}
