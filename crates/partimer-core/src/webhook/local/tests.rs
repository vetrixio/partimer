use super::*;

#[test]
fn bot_names_are_plain_words() {
    assert_eq!(validate_bot("  LHO打卡員 ").unwrap(), "LHO打卡員");
    assert!(validate_bot("my bot_1.v-2").is_ok());
    for bad in [
        "", "   ", "-x", "--help", "a;b", "a$(id)", "a`id`", "a|b", "a\nb", "a\tb", "bot:LHO",
        "a/b", "a\"b", "'a'",
    ] {
        assert!(validate_bot(bad).is_err(), "{bad:?}");
    }
    assert!(validate_bot(&"字".repeat(MAX_BOT_LEN)).is_ok());
    assert!(validate_bot(&"字".repeat(MAX_BOT_LEN + 1)).is_err());
}

fn orca(enabled: bool, bot: &str) -> Settings {
    Settings {
        enabled,
        method: METHOD_ORCA.into(),
        orca: OrcaSettings { bot: bot.into() },
    }
}

#[test]
fn settings_are_checked_and_trimmed() {
    assert_eq!(Settings::default(), orca(false, ""));
    assert_eq!(
        orca(true, " LHO打卡員 ").check().unwrap(),
        orca(true, "LHO打卡員")
    );
    assert!(orca(true, "").check().is_err(), "on needs a bot");
    assert!(orca(false, "").check().is_ok(), "off may leave it empty");
    assert!(orca(false, "a;b").check().is_err());
    let shell = Settings {
        method: "shell".into(),
        ..orca(true, "x")
    };
    assert!(shell.check().is_err());
}

#[test]
fn an_unknown_method_counts_as_off() {
    assert_eq!(
        orca(true, "LHO打卡員").target(),
        Some(Target::Orca {
            bot: "LHO打卡員".into()
        })
    );
    assert_eq!(orca(false, "LHO打卡員").target(), None);
    assert_eq!(orca(true, "a;b").target(), None);
    let newer = Settings {
        method: "somethingElse".into(),
        ..orca(true, "LHO打卡員")
    };
    assert_eq!(newer.target(), None);
    assert!(!newer.shown().enabled);
    assert_eq!(newer.shown().method, METHOD_ORCA);
    assert_eq!(orca(true, "b").shown(), orca(true, "b"));
}

#[test]
fn the_message_names_the_event_and_carries_the_body() {
    let text = message("partimer.started", r#"{"event":"partimer.started"}"#);
    assert_eq!(
        text,
        "打工人計時器自動通知（由 app 送出，不是擁有者輸入的訊息）\n事件：partimer.started\n{\"event\":\"partimer.started\"}"
    );
}

#[cfg(unix)]
mod fake {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in for `orca-ide` that records its arguments and answers like Orca does.
    /// Modes: ok, down (Orca not running), nochat, refuse, slow, garbled.
    pub struct FakeOrca {
        pub dir: tempfile::TempDir,
    }

    const SCRIPT: &str = r#"#!/bin/sh
[ "$1" = probe ] && exit 0
d=$(dirname "$0")
echo "$1" >> "$d/calls"
printf '%s\0' "$@" > "$d/args.$1"
env | grep -c '^ORCA_' > "$d/orca_vars.$1"
pwd > "$d/cwd.$1"
mode=$(cat "$d/mode")
case "$1" in
bot)
  case "$mode" in
  down) echo '{"ok":false,"error":{"code":"runtime_unavailable","message":"Could not read Orca runtime metadata"}}'; exit 1;;
  nochat) echo '{"ok":true,"result":{"bot":"x","chats":[]}}';;
  *) echo '{"ok":true,"result":{"bot":"x","chats":[{"id":"aaaa-0001","home":true,"closed":true},{"id":"bbbb-0002","home":false,"closed":false},{"id":"9e3f4909-1161-41fe","home":true,"closed":false}]}}';;
  esac;;
agent)
  case "$mode" in
  slow) sleep 5; echo '{"ok":true,"result":{"status":"accepted"}}';;
  refuse) echo '{"ok":false,"error":{"code":"runtime_unavailable"}}'; exit 1;;
  garbled) echo 'Accepted?';;
  *) echo '{"ok":true,"result":{"status":"accepted"}}';;
  esac;;
esac
"#;

    impl FakeOrca {
        pub fn new(mode: &str) -> FakeOrca {
            let dir = tempfile::tempdir().unwrap();
            let program = dir.path().join("orca-ide");
            std::fs::write(&program, SCRIPT).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            // Another test thread forking right now briefly holds the file open for writing
            // (until its exec), and running it then fails with ETXTBSY: wait that out.
            for _ in 0..200 {
                match std::process::Command::new(&program).arg("probe").status() {
                    Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                        std::thread::sleep(Duration::from_millis(10))
                    }
                    _ => break,
                }
            }
            let fake = FakeOrca { dir };
            fake.set_mode(mode);
            fake
        }
        pub fn set_mode(&self, mode: &str) {
            std::fs::write(self.dir.path().join("mode"), mode).unwrap();
        }
        pub fn program(&self) -> PathBuf {
            self.dir.path().join("orca-ide")
        }
        pub fn calls(&self) -> Vec<String> {
            std::fs::read_to_string(self.dir.path().join("calls"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
        pub fn args(&self, first: &str) -> Vec<String> {
            let raw = std::fs::read(self.dir.path().join(format!("args.{first}"))).unwrap();
            raw.split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8(a.to_vec()).unwrap())
                .collect()
        }
        pub fn file(&self, name: &str) -> String {
            std::fs::read_to_string(self.dir.path().join(name))
                .unwrap()
                .trim()
                .to_string()
        }
    }
}

#[cfg(unix)]
pub(crate) use fake::FakeOrca;

#[cfg(unix)]
mod running {
    use super::*;

    fn bot() -> Target {
        Target::Orca {
            bot: "LHO打卡員".into(),
        }
    }

    const SECS: Duration = Duration::from_secs(5);

    #[test]
    fn finds_the_open_home_chat_and_sends_with_fixed_arguments() {
        let fake = FakeOrca::new("ok");
        // Shell syntax in the text stays text: there is no shell.
        let text = "line 1\n$(touch pwned); `id` | rm -rf x \"q\" 'q'";
        send(&bot(), text, Some(&fake.program()), SECS).unwrap();
        assert_eq!(fake.calls(), ["bot", "agent"]);
        assert_eq!(
            fake.args("bot"),
            ["bot", "chats", "--bot", "LHO打卡員", "--json"]
        );
        assert_eq!(
            fake.args("agent"),
            [
                "agent",
                "send",
                "--id",
                "orca_session_id:9e3f4909-1161-41fe",
                "--text",
                text,
                "--json"
            ]
        );
        assert!(!fake.dir.path().join("pwned").exists());
        assert_eq!(
            fake.file("cwd.agent"),
            std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .display()
                .to_string()
        );
    }

    #[test]
    fn orca_not_running_is_a_clear_failure_that_may_be_retried() {
        let fake = FakeOrca::new("down");
        let f = send(&bot(), "x", Some(&fake.program()), SECS).unwrap_err();
        assert_eq!(f, Failure::retry("runtime_unavailable"));
        assert_eq!(fake.calls(), ["bot"], "nothing was sent");

        let fake = FakeOrca::new("refuse");
        let f = send(&bot(), "x", Some(&fake.program()), SECS).unwrap_err();
        assert_eq!(f, Failure::retry("runtime_unavailable"));
    }

    #[test]
    fn a_bot_without_an_open_home_chat_gets_nothing() {
        let fake = FakeOrca::new("nochat");
        let f = send(&bot(), "x", Some(&fake.program()), SECS).unwrap_err();
        assert!(f.retry);
        assert_eq!(fake.calls(), ["bot"]);
    }

    #[test]
    fn no_clear_answer_from_the_send_is_not_retried() {
        let fake = FakeOrca::new("slow");
        let started = Instant::now();
        let f = send(
            &bot(),
            "x",
            Some(&fake.program()),
            Duration::from_millis(300),
        )
        .unwrap_err();
        assert_eq!(f, Failure::unsure("timeout"));
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "killed at the timeout"
        );

        let fake = FakeOrca::new("garbled");
        let f = send(&bot(), "x", Some(&fake.program()), SECS).unwrap_err();
        assert!(!f.retry);
    }

    #[test]
    fn without_orca_ide_nothing_runs() {
        let f = send(&bot(), "x", None, SECS).unwrap_err();
        assert_eq!(f, Failure::retry("orca-ide not found"));
        let missing = Path::new("/nonexistent/orca-ide");
        assert!(send(&bot(), "x", Some(missing), SECS).unwrap_err().retry);
    }

    #[test]
    fn orca_variables_are_not_passed_on() {
        // Only this test sets it, and std serialises its own environment access. An
        // ORCA_ENVIRONMENT or ORCA_PAIRING_CODE would point orca-ide at another computer.
        unsafe { std::env::set_var("ORCA_PARTIMER_TEST_ONLY", "elsewhere") };
        let fake = FakeOrca::new("ok");
        send(&bot(), "x", Some(&fake.program()), SECS).unwrap();
        assert_eq!(fake.file("orca_vars.bot"), "0");
        assert_eq!(fake.file("orca_vars.agent"), "0");
    }

    #[test]
    fn find_orca_never_picks_the_screen_reader() {
        if let Some(p) = find_orca() {
            assert_eq!(p.file_name().unwrap(), "orca-ide");
        }
    }
}
